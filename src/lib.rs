//! `dump!` and `dd!` for [Laravel Rust](https://laravel.com/rust), streamed to a dump server
//! instead of your responses: a coloured terminal, a self-contained HTML file, JSON lines, or a
//! live browser viewer with search and filters.
//!
//! A community port of [beyondcode/laravel-dump-server](https://github.com/beyondcode/laravel-dump-server)
//! (MIT, Beyond Code GmbH), following Symfony VarDumper's `server:dump`. Not affiliated with
//! Laravel, Beyond Code or Symfony.
//!
//! ```ignore
//! // src/app.rs
//! Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(laravel_dump_server::DumpServerServiceProvider);
//!     })
//! ```
//!
//! ```sh
//! cargo run -- dump-server --web      # terminal output, plus the viewer on http://127.0.0.1:9913
//! ```
//!
//! ```ignore
//! use laravel_dump_server::{dump, dd, dumper, Color};
//!
//! let user = dump!(User::find(id).await?);        // returns the value, like dbg!
//! dumper!().label("cart").color(Color::Red).json(&cart);
//! let posts = dumper!().measure("load posts", Post::all()).await;
//! dd!(order);                                     // dump, then stop
//! ```
//!
//! Dumps are sent while `APP_DEBUG` is on (or `DUMP_SERVER_ENABLED=true`). When no server is
//! listening they go to standard error (`DUMP_SERVER_FALLBACK=stderr`, the default) or nowhere
//! (`none`); the request never waits for the server. See [`DumpServerConfig`].
//!
//! Tests: [`capture`] collects a future's dumps instead of sending them, and
//! [`assert_no_dumps`] fails when code under test still has a stray `dump!`.
#![cfg_attr(docsrs, feature(doc_cfg))]

mod client;
mod context;
mod dump;
mod render;
mod server;

#[cfg(feature = "queries")]
mod queries;

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use laravel::config::{Config, Env, Section};
use laravel::console::{Console, clap};
use laravel::container::{Container, Registrar};
use laravel::foundation::{Application, ServiceProvider};
use laravel::http::{Middleware, Next, Request, Response};

pub use client::{Fallback, Settings, capture, configure, enabled, flush, send, settings};
pub use context::scope;
pub use dump::{Color, Context, Dump, Filter, Kind, clock};
pub use render::{editor_link, escape, html_dump, html_header, terminal, viewer_page};
pub use server::{Format, KEEP, Printer, Server};

/// The default server host.
pub const DEFAULT_HOST: &str = "127.0.0.1";
/// The default server port (Symfony's `server:dump` port).
pub const DEFAULT_PORT: u16 = 9912;
/// The default live viewer port.
pub const DEFAULT_VIEWER_PORT: u16 = 9913;

/// Dump each value with `{:#?}` and return it, like [`dbg!`]. With no argument, dumps a
/// "reached here" message.
///
/// ```
/// let n = laravel_dump_server::dump!(1 + 1);
/// assert_eq!(n, 2);
/// ```
#[macro_export]
macro_rules! dump {
    () => {
        $crate::dumper!().message("dump!() reached")
    };
    ($val:expr $(,)?) => {
        match $val {
            tmp => {
                $crate::dumper!().label(stringify!($val)).debug(&tmp);
                tmp
            }
        }
    };
    ($($val:expr),+ $(,)?) => {
        ($($crate::dump!($val)),+,)
    };
}

/// Dump a value as JSON (any `serde::Serialize`) and return it. The viewer shows the tree.
#[macro_export]
macro_rules! dump_json {
    ($val:expr $(,)?) => {
        match $val {
            tmp => {
                $crate::dumper!().label(stringify!($val)).json(&tmp);
                tmp
            }
        }
    };
}

/// Dump each value, wait for the dumps to reach the server, then panic ("dump and die").
///
/// In an HTTP request the framework answers the panic with an error response; in a command
/// the command stops.
#[macro_export]
macro_rules! dd {
    ($($val:expr),* $(,)?) => {{
        $( $crate::dumper!().label(stringify!($val)).kind($crate::Kind::Die).debug(&$val); )*
        $crate::die(file!(), line!())
    }};
}

/// A [`Dumper`] at the call site, for labels, colours, JSON, messages and timings.
#[macro_export]
macro_rules! dumper {
    () => {
        $crate::Dumper::at(file!(), line!(), column!())
    };
}

/// Flush and panic; what [`dd!`] ends with.
#[track_caller]
pub fn die(file: &str, line: u32) -> ! {
    flush(Duration::from_millis(500));
    panic!("dd() at {file}:{line}");
}

/// Builds one dump at a source location. Get one with [`dumper!`].
#[derive(Clone, Debug)]
#[must_use = "a Dumper sends nothing until debug, json, message or measure is called"]
pub struct Dumper {
    file: &'static str,
    line: u32,
    column: u32,
    label: Option<String>,
    color: Option<Color>,
    kind: Option<Kind>,
}

impl Dumper {
    /// A dumper for `file:line:column`.
    pub fn at(file: &'static str, line: u32, column: u32) -> Self {
        Self {
            file,
            line,
            column,
            label: None,
            color: None,
            kind: None,
        }
    }

    /// Set the label.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Set a colour tag.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Override the kind.
    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = Some(kind);
        self
    }

    fn build(self, kind: Kind, text: String) -> Dump {
        let mut d = Dump::new(
            self.kind.unwrap_or(kind),
            text,
            self.file,
            self.line,
            self.column,
        );
        d.label = self.label;
        d.color = self.color;
        d
    }

    /// Dump `value` with `{:#?}`.
    pub fn debug<T: fmt::Debug + ?Sized>(self, value: &T) {
        if !enabled() {
            return;
        }
        let mut d = self.build(Kind::Dump, format!("{value:#?}"));
        d.type_name = Some(std::any::type_name::<T>().to_owned());
        send(d);
    }

    /// Dump `value` as JSON. A value that can't be serialized is dumped as the error.
    pub fn json<T: serde::Serialize + ?Sized>(self, value: &T) {
        if !enabled() {
            return;
        }
        let ty = std::any::type_name::<T>().to_owned();
        let mut d = match serde_json::to_value(value) {
            Ok(v) => {
                let text = serde_json::to_string_pretty(&v).unwrap_or_default();
                let mut d = self.build(Kind::Json, text);
                d.value = Some(v);
                d
            }
            Err(e) => self.build(Kind::Json, format!("<not serializable: {e}>")),
        };
        d.type_name = Some(ty);
        send(d);
    }

    /// Dump a text message.
    pub fn message(self, text: impl fmt::Display) {
        if enabled() {
            send(self.build(Kind::Message, text.to_string()));
        }
    }

    /// Run `future`, dump how long it took under `label`, and return its output.
    pub async fn measure<F: Future>(self, label: impl Into<String>, future: F) -> F::Output {
        let start = Instant::now();
        let out = future.await;
        if enabled() {
            let took = start.elapsed();
            let mut d = self.label(label).build(
                Kind::Measure,
                format!("{:.3} ms", took.as_secs_f64() * 1000.0),
            );
            d.type_name = None;
            send(d);
        }
        out
    }
}

/// Settings, read from the environment.
#[derive(Clone, Debug, Section)]
pub struct DumpServerConfig {
    /// Send dumps. Unset: on while `APP_DEBUG` is on.
    #[env("DUMP_SERVER_ENABLED")]
    pub enabled: Option<bool>,
    /// The server host.
    #[env("DUMP_SERVER_HOST", default = "127.0.0.1")]
    pub host: String,
    /// The server port.
    #[env("DUMP_SERVER_PORT", default = 9912)]
    pub port: u16,
    /// `stderr` (print dumps there when no server listens) or `none`.
    #[env("DUMP_SERVER_FALLBACK", default = "stderr")]
    pub fallback: String,
    /// The live viewer port for `dump-server --web`.
    #[env("DUMP_SERVER_VIEWER_PORT", default = 9913)]
    pub viewer_port: u16,
    /// Editor for file links: `vscode`, `cursor`, `zed`, `phpstorm`, `idea`, `sublime`, or a
    /// template with `{file}` and `{line}`.
    #[env("DUMP_SERVER_EDITOR")]
    pub editor: Option<String>,
    /// With the `queries` feature: send every SQL query.
    #[env("DUMP_SERVER_QUERIES", default = true)]
    pub queries: bool,
    /// With the `queries` feature: send the query detector's findings per request.
    #[env("DUMP_SERVER_FINDINGS", default = true)]
    pub findings: bool,
}

impl DumpServerConfig {
    /// The client settings this configuration gives, with the app's debug flag.
    #[must_use]
    pub fn settings(&self, debug: bool) -> Settings {
        Settings {
            enabled: self.enabled.unwrap_or(debug),
            addr: format!("{}:{}", self.host, self.port),
            fallback: Fallback::parse(&self.fallback),
        }
    }
}

/// Registers the settings, the [`DumpContext`] middleware, the `dump-server` command and,
/// with the `queries` feature, the query feed.
#[derive(Clone, Copy, Debug, Default)]
pub struct DumpServerServiceProvider;

impl ServiceProvider for DumpServerServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        let debug = app.config().app.debug;
        let config = app.config().section::<DumpServerConfig>().clone();
        let settings = config.settings(debug);
        #[cfg(feature = "queries")]
        queries::configure(config.queries, config.findings);
        if settings.enabled {
            app.middleware().append(DumpContext);
        }
        configure(settings);
        app.commands().add::<DumpServerCommand>();
    }

    async fn boot(&self, _app: &Container) -> laravel::Result<()> {
        #[cfg(feature = "queries")]
        if settings().enabled {
            laravel::db::listen(queries::record);
        }
        Ok(())
    }
}

/// Global middleware: groups a request's dumps under its method and path.
#[derive(Clone, Copy, Debug, Default)]
pub struct DumpContext;

impl Middleware for DumpContext {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let ctx = Context {
            source: "http".into(),
            method: Some(request.method().to_string()),
            path: Some(request.path().to_owned()),
            id: context::next_id(),
        };
        #[cfg(feature = "queries")]
        let response = context::with(ctx, queries::scoped(next.run(request))).await;
        #[cfg(not(feature = "queries"))]
        let response = context::with(ctx, next.run(request)).await;
        Ok(response)
    }
}

/// Start the dump server: `cargo run -- dump-server`.
#[derive(Debug, clap::Parser)]
#[command(name = "dump-server")]
pub struct DumpServerCommand {
    /// Host to listen on, instead of `DUMP_SERVER_HOST`.
    #[arg(long)]
    pub host: Option<String>,
    /// Port to listen on, instead of `DUMP_SERVER_PORT`.
    #[arg(long)]
    pub port: Option<u16>,
    /// `cli`, `html` or `json`.
    #[arg(long, default_value = "cli")]
    pub format: String,
    /// Append to this file instead of printing (use with `--format=html` for a dump page).
    #[arg(long, value_name = "FILE")]
    pub output: Option<PathBuf>,
    /// Also serve the live browser viewer.
    #[arg(long)]
    pub web: bool,
    /// Viewer port, instead of `DUMP_SERVER_VIEWER_PORT`.
    #[arg(long)]
    pub web_port: Option<u16>,
    /// Only these kinds, comma-separated: dump, json, message, measure, query, finding, die.
    #[arg(long, value_delimiter = ',')]
    pub only: Vec<String>,
    /// Only dumps whose label contains this (repeatable).
    #[arg(long)]
    pub label: Vec<String>,
    /// Only dumps that contain this text.
    #[arg(long)]
    pub grep: Option<String>,
    /// Editor for file links, instead of `DUMP_SERVER_EDITOR`.
    #[arg(long)]
    pub editor: Option<String>,
    /// No ANSI colours.
    #[arg(long)]
    pub no_color: bool,
}

impl DumpServerCommand {
    /// The filter the options give.
    ///
    /// # Errors
    ///
    /// When `--only` names an unknown kind.
    pub fn filter(&self) -> Result<Filter, String> {
        let kinds = self
            .only
            .iter()
            .filter(|k| !k.trim().is_empty())
            .map(|k| Kind::parse(k).ok_or_else(|| format!("unknown kind `{k}`")))
            .collect::<Result<_, _>>()?;
        Ok(Filter {
            kinds,
            labels: self.label.clone(),
            grep: self.grep.clone(),
        })
    }
}

#[laravel::console::command(long_running)]
impl DumpServerCommand {
    async fn handle(self, app: &Application, console: &mut Console) -> laravel::Result<u8> {
        let config = app.config().section::<DumpServerConfig>().clone();
        let host = self.host.clone().unwrap_or_else(|| config.host.clone());
        let port = self.port.unwrap_or(config.port);
        let editor = self.editor.clone().or_else(|| config.editor.clone());
        let Some(format) = Format::parse(&self.format) else {
            console.error(format!(
                "unknown format `{}`: use cli, html or json",
                self.format
            ));
            return Ok(2);
        };
        let filter = match self.filter() {
            Ok(f) => f,
            Err(e) => {
                console.error(e);
                return Ok(2);
            }
        };
        let server = match Server::bind((host.as_str(), port)).await {
            Ok(s) => s,
            Err(e) => {
                console.error(format!("can't listen on {host}:{port}: {e}"));
                return Ok(1);
            }
        };
        console.info(format!(
            "Dump server listening on {}. Press Ctrl+C to stop.",
            server.local_addr()
        ));
        if self.web {
            let web_port = self.web_port.unwrap_or(config.viewer_port);
            match server
                .serve_viewer((host.as_str(), web_port), editor.clone())
                .await
            {
                Ok(addr) => console.info(format!("Live viewer: http://{addr}")),
                Err(e) => console.warn(format!("viewer not started on port {web_port}: {e}")),
            }
        }
        let mut printer = match &self.output {
            Some(path) => match Printer::to_file(format, filter, path) {
                Ok(p) => {
                    console.info(format!("Writing to {}", path.display()));
                    p
                }
                Err(e) => {
                    console.error(format!("can't open {}: {e}", path.display()));
                    return Ok(1);
                }
            },
            None => Printer::new(format, filter, Box::new(std::io::stdout()))
                .color(!self.no_color && std::env::var_os("NO_COLOR").is_none()),
        }
        .editor(editor);
        let mut rx = server.subscribe();
        loop {
            match rx.recv().await {
                Ok(d) => {
                    if let Err(e) = printer.print(&d) {
                        console.error(format!("write failed: {e}"));
                        return Ok(1);
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    console.warn(format!("skipped {n} dumps (output too slow)"));
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(0),
            }
        }
    }
}

/// Run `future` and panic, listing each location, if it dumped anything. Use it in tests and CI
/// so no stray `dump!` ships.
pub async fn assert_no_dumps<F: Future>(future: F) -> F::Output {
    let (out, dumps) = capture(future).await;
    assert!(
        dumps.is_empty(),
        "expected no dumps, found {}:\n{}",
        dumps.len(),
        dumps
            .iter()
            .map(|d| format!(
                "  {} [{}] {}",
                d.location(),
                d.kind,
                d.label.as_deref().unwrap_or("")
            ))
            .collect::<Vec<_>>()
            .join("\n")
    );
    out
}
