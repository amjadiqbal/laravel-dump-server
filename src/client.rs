//! Sending dumps: settings, the background sender, the fallback and test capture.

use std::io::Write as _;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};

use crate::dump::Dump;

/// What to do with a dump when no server is listening.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    /// Print it to standard error, as Symfony's dumper does.
    Stderr,
    /// Drop it.
    None,
}

impl Fallback {
    /// `stderr` or `none` (anything else: `stderr`).
    #[must_use]
    pub fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "silent" | "false" => Self::None,
            _ => Self::Stderr,
        }
    }
}

/// How the app sends dumps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Send dumps at all. When off, `dump!` only returns its value.
    pub enabled: bool,
    /// The server's `host:port`.
    pub addr: String,
    /// What to do when the server isn't running.
    pub fallback: Fallback,
}

impl Settings {
    /// From `DUMP_SERVER_ENABLED`, `DUMP_SERVER_HOST`, `DUMP_SERVER_PORT` and
    /// `DUMP_SERVER_FALLBACK`. Enabled by default in debug builds only.
    #[must_use]
    pub fn from_env() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let enabled = var("DUMP_SERVER_ENABLED").map_or(cfg!(debug_assertions), |v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "on" | "yes"
            )
        });
        let host = var("DUMP_SERVER_HOST").unwrap_or_else(|| crate::DEFAULT_HOST.to_owned());
        let port = var("DUMP_SERVER_PORT")
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or(crate::DEFAULT_PORT);
        Self {
            enabled,
            addr: format!("{host}:{port}"),
            fallback: Fallback::parse(&var("DUMP_SERVER_FALLBACK").unwrap_or_default()),
        }
    }
}

static SETTINGS: RwLock<Option<Settings>> = RwLock::new(None);

/// Replace the settings (the service provider calls this from the configuration).
pub fn configure(settings: Settings) {
    *SETTINGS.write().unwrap_or_else(PoisonError::into_inner) = Some(settings);
}

/// The current settings: the configured ones, or [`Settings::from_env`].
#[must_use]
pub fn settings() -> Settings {
    if let Some(s) = SETTINGS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return s;
    }
    let s = Settings::from_env();
    configure(s.clone());
    s
}

tokio::task_local! {
    static CAPTURE: Arc<Mutex<Vec<Dump>>>;
}

fn capturing() -> bool {
    CAPTURE.try_with(|_| ()).is_ok()
}

/// Whether a dump made now would go anywhere. The macros check this before formatting.
#[must_use]
pub fn enabled() -> bool {
    capturing() || settings().enabled
}

/// Send one dump: into the test capture if there is one, else to the server.
pub fn send(dump: Dump) {
    let dump = match CAPTURE.try_with(|c| {
        c.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(dump.clone());
    }) {
        Ok(()) => return,
        Err(_) => dump,
    };
    if !settings().enabled {
        return;
    }
    let _ = sender()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .send(Msg::Dump(Box::new(dump)));
}

/// Wait (up to `timeout`) until every dump sent so far has been written or dropped.
pub fn flush(timeout: Duration) {
    if capturing() || !settings().enabled {
        return;
    }
    let (tx, rx) = mpsc::sync_channel(1);
    if sender()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .send(Msg::Flush(tx))
        .is_ok()
    {
        let _ = rx.recv_timeout(timeout);
    }
}

/// Run `future` and return what it dumped instead of sending it.
pub async fn capture<F: std::future::Future>(future: F) -> (F::Output, Vec<Dump>) {
    let store = Arc::new(Mutex::new(Vec::new()));
    let out = CAPTURE.scope(store.clone(), future).await;
    let dumps = std::mem::take(&mut *store.lock().unwrap_or_else(PoisonError::into_inner));
    (out, dumps)
}

enum Msg {
    Dump(Box<Dump>),
    Flush(mpsc::SyncSender<()>),
}

fn sender() -> &'static Mutex<mpsc::Sender<Msg>> {
    static SENDER: OnceLock<Mutex<mpsc::Sender<Msg>>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Msg>();
        std::thread::Builder::new()
            .name("dump-server-client".into())
            .spawn(move || Connection::default().run(&rx))
            .expect("spawn the dump sender thread");
        Mutex::new(tx)
    })
}

/// How long to wait before trying an unreachable server again.
const RETRY: Duration = Duration::from_millis(500);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(150);

#[derive(Default)]
struct Connection {
    stream: Option<(String, TcpStream)>,
    failed_at: Option<(String, Instant)>,
}

impl Connection {
    fn run(mut self, rx: &mpsc::Receiver<Msg>) {
        while let Ok(msg) = rx.recv() {
            match msg {
                Msg::Dump(dump) => self.deliver(&dump),
                Msg::Flush(done) => {
                    let _ = done.send(());
                }
            }
        }
    }

    fn deliver(&mut self, dump: &Dump) {
        let settings = settings();
        let Ok(mut line) = serde_json::to_string(dump) else {
            return;
        };
        line.push('\n');
        if let Some(stream) = self.stream(&settings.addr) {
            if stream.write_all(line.as_bytes()).is_ok() {
                return;
            }
            self.stream = None;
            // The server may have restarted: one immediate retry.
            if let Some(stream) = self.stream(&settings.addr)
                && stream.write_all(line.as_bytes()).is_ok()
            {
                return;
            }
            self.stream = None;
        }
        if settings.fallback == Fallback::Stderr {
            let _ = writeln!(
                std::io::stderr(),
                "{}",
                crate::render::terminal(dump, false)
            );
        }
    }

    fn stream(&mut self, addr: &str) -> Option<&mut TcpStream> {
        if self.stream.as_ref().is_some_and(|(a, _)| a != addr) {
            self.stream = None;
        }
        if self.stream.is_none() {
            if let Some((a, at)) = &self.failed_at
                && a == addr
                && at.elapsed() < RETRY
            {
                return None;
            }
            match connect(addr) {
                Some(s) => {
                    self.failed_at = None;
                    self.stream = Some((addr.to_owned(), s));
                }
                None => {
                    self.failed_at = Some((addr.to_owned(), Instant::now()));
                    return None;
                }
            }
        }
        self.stream.as_mut().map(|(_, s)| s)
    }
}

fn connect(addr: &str) -> Option<TcpStream> {
    let addr = addr.to_socket_addrs().ok()?.next()?;
    let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).ok()?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    Some(stream)
}
