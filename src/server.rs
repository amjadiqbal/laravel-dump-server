//! The dump server: receives dumps over TCP and hands them to outputs and the live viewer.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, Write as _};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream, ToSocketAddrs};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use crate::dump::{Dump, Filter};
use crate::render;

/// How many dumps the server keeps for viewers that connect later.
pub const KEEP: usize = 2000;

/// A running dump server. Dropping it stops it.
#[derive(Debug)]
pub struct Server {
    addr: SocketAddr,
    tx: broadcast::Sender<Dump>,
    recent: Arc<Mutex<VecDeque<Dump>>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Server {
    /// Listen for apps on `addr` (port `0` picks a free one).
    ///
    /// # Errors
    ///
    /// When the address can't be bound, such as when another server already listens there.
    pub async fn bind(addr: impl ToSocketAddrs) -> io::Result<Self> {
        let listener = TcpListener::bind(addr).await?;
        let addr = listener.local_addr()?;
        let (tx, _) = broadcast::channel(1024);
        let recent = Arc::new(Mutex::new(VecDeque::new()));
        let accept = {
            let (tx, recent) = (tx.clone(), recent.clone());
            tokio::spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(read_app(stream, tx.clone(), recent.clone()));
                }
            })
        };
        Ok(Self {
            addr,
            tx,
            recent,
            tasks: Mutex::new(vec![accept]),
        })
    }

    /// The address apps send to.
    #[must_use]
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Every dump received from now on.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Dump> {
        self.tx.subscribe()
    }

    /// The last [`KEEP`] dumps, oldest first.
    #[must_use]
    pub fn recent(&self) -> Vec<Dump> {
        self.recent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    /// Forget the kept dumps.
    pub fn clear(&self) {
        self.recent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Serve the live browser viewer on `addr`: `/` (the page), `/events` (server-sent events)
    /// and `/dumps.json`. Returns the bound address.
    ///
    /// # Errors
    ///
    /// When the address can't be bound.
    pub async fn serve_viewer(
        &self,
        addr: impl ToSocketAddrs,
        editor: Option<String>,
    ) -> io::Result<SocketAddr> {
        let listener = TcpListener::bind(addr).await?;
        let bound = listener.local_addr()?;
        let page: Arc<str> = render::viewer_page(editor.as_deref()).into();
        let (tx, recent) = (self.tx.clone(), self.recent.clone());
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve_http(
                    stream,
                    page.clone(),
                    tx.subscribe(),
                    recent.clone(),
                ));
            }
        });
        self.tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(task);
        Ok(bound)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        for t in self
            .tasks
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
        {
            t.abort();
        }
    }
}

async fn read_app(
    stream: TcpStream,
    tx: broadcast::Sender<Dump>,
    recent: Arc<Mutex<VecDeque<Dump>>>,
) {
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(dump) = serde_json::from_str::<Dump>(&line) else {
            continue;
        };
        {
            let mut r = recent.lock().unwrap_or_else(PoisonError::into_inner);
            if r.len() == KEEP {
                r.pop_front();
            }
            r.push_back(dump.clone());
        }
        let _ = tx.send(dump);
    }
}

async fn serve_http(
    mut stream: TcpStream,
    page: Arc<str>,
    mut rx: broadcast::Receiver<Dump>,
    recent: Arc<Mutex<VecDeque<Dump>>>,
) {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 16 * 1024 {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut first = head.lines().next().unwrap_or_default().split_whitespace();
    let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or("/"));
    let path = target.split('?').next().unwrap_or("/");
    let snapshot = || {
        recent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect::<Vec<_>>()
    };
    let (status, kind, body) = match (method, path) {
        ("GET", "/") => ("200 OK", "text/html; charset=utf-8", page.to_string()),
        ("GET", "/dumps.json") => (
            "200 OK",
            "application/json",
            serde_json::to_string(&snapshot()).unwrap_or_default(),
        ),
        ("GET", "/events") => {
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-store\r\nx-content-type-options: nosniff\r\nconnection: keep-alive\r\n\r\n";
            if stream.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            for d in snapshot() {
                if write_event(&mut stream, &d).await.is_err() {
                    return;
                }
            }
            loop {
                match rx.recv().await {
                    Ok(d) => {
                        if write_event(&mut stream, &d).await.is_err() {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        }
        _ => ("404 Not Found", "text/plain", "not found".to_owned()),
    };
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\ncache-control: no-store\r\nx-content-type-options: nosniff\r\ncontent-security-policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

async fn write_event(stream: &mut TcpStream, dump: &Dump) -> io::Result<()> {
    let json = serde_json::to_string(dump).map_err(io::Error::other)?;
    stream
        .write_all(format!("data: {json}\n\n").as_bytes())
        .await
}

/// How the `dump-server` command prints dumps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Coloured terminal text.
    Cli,
    /// A self-contained HTML document.
    Html,
    /// One JSON object per line.
    Json,
}

impl Format {
    /// `cli`, `html` or `json`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "cli" | "terminal" | "text" => Some(Self::Cli),
            "html" => Some(Self::Html),
            "json" | "jsonl" | "ndjson" => Some(Self::Json),
            _ => None,
        }
    }
}

/// Writes dumps in one [`Format`] to standard output or a file, after a [`Filter`].
pub struct Printer {
    format: Format,
    filter: Filter,
    color: bool,
    editor: Option<String>,
    out: Box<dyn io::Write + Send>,
    started: bool,
}

impl std::fmt::Debug for Printer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Printer")
            .field("format", &self.format)
            .field("filter", &self.filter)
            .finish_non_exhaustive()
    }
}

impl Printer {
    /// A printer to `out`.
    #[must_use]
    pub fn new(format: Format, filter: Filter, out: Box<dyn io::Write + Send>) -> Self {
        Self {
            format,
            filter,
            color: false,
            editor: None,
            out,
            started: false,
        }
    }

    /// A printer that appends to the file at `path` (an HTML file gets its header when new).
    ///
    /// # Errors
    ///
    /// When the file can't be opened.
    pub fn to_file(format: Format, filter: Filter, path: &Path) -> io::Result<Self> {
        let existed = path.metadata().is_ok_and(|m| m.len() > 0);
        let file: File = OpenOptions::new().create(true).append(true).open(path)?;
        let mut p = Self::new(format, filter, Box::new(file));
        p.started = existed;
        Ok(p)
    }

    /// Use ANSI colours (terminal format).
    #[must_use]
    pub fn color(mut self, on: bool) -> Self {
        self.color = on;
        self
    }

    /// Editor for file links (HTML format), see [`render::editor_link`].
    #[must_use]
    pub fn editor(mut self, editor: Option<String>) -> Self {
        self.editor = editor;
        self
    }

    /// Print `dump` if it passes the filter. Returns whether it was printed.
    ///
    /// # Errors
    ///
    /// When writing fails.
    pub fn print(&mut self, dump: &Dump) -> io::Result<bool> {
        if !self.filter.matches(dump) {
            return Ok(false);
        }
        match self.format {
            Format::Cli => writeln!(self.out, "{}\n", render::terminal(dump, self.color))?,
            Format::Json => writeln!(
                self.out,
                "{}",
                serde_json::to_string(dump).map_err(io::Error::other)?
            )?,
            Format::Html => {
                if !self.started {
                    self.out.write_all(render::html_header().as_bytes())?;
                }
                self.out
                    .write_all(render::html_dump(dump, self.editor.as_deref()).as_bytes())?;
            }
        }
        self.started = true;
        self.out.flush()?;
        Ok(true)
    }
}
