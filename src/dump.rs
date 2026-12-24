//! The dump record that travels from the app to the server.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// What a dump is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A value, printed with `{:#?}` ([`dump!`](crate::dump!)).
    Dump,
    /// A value serialized to JSON ([`dump_json!`](crate::dump_json!)).
    Json,
    /// A text message.
    Message,
    /// How long something took ([`Dumper::measure`](crate::Dumper::measure)).
    Measure,
    /// A SQL query (`queries` feature).
    Query,
    /// A query detector finding: N+1, duplicate, slow or over budget (`queries` feature).
    Finding,
    /// The dump of [`dd!`](crate::dd!) before it stops.
    Die,
}

impl Kind {
    /// Every kind, in display order.
    pub const ALL: [Self; 7] = [
        Self::Dump,
        Self::Json,
        Self::Message,
        Self::Measure,
        Self::Query,
        Self::Finding,
        Self::Die,
    ];

    /// The lowercase name used on the wire and in filters.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dump => "dump",
            Self::Json => "json",
            Self::Message => "message",
            Self::Measure => "measure",
            Self::Query => "query",
            Self::Finding => "finding",
            Self::Die => "die",
        }
    }

    /// Parse a lowercase name.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|k| k.as_str() == name.trim().to_ascii_lowercase())
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A colour tag, as Ray has, shown in the terminal and the viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    /// Red.
    Red,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Yellow.
    Yellow,
    /// Purple.
    Purple,
    /// Gray.
    Gray,
}

impl Color {
    /// The ANSI foreground code.
    #[must_use]
    pub fn ansi(self) -> &'static str {
        match self {
            Self::Red => "31",
            Self::Green => "32",
            Self::Yellow => "33",
            Self::Blue => "34",
            Self::Purple => "35",
            Self::Gray => "90",
        }
    }

    /// A CSS colour for the HTML outputs.
    #[must_use]
    pub fn css(self) -> &'static str {
        match self {
            Self::Red => "#ef4444",
            Self::Green => "#22c55e",
            Self::Blue => "#3b82f6",
            Self::Yellow => "#eab308",
            Self::Purple => "#a855f7",
            Self::Gray => "#9ca3af",
        }
    }
}

/// Where the dump came from: an HTTP request, a console command, a job or a test.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    /// `http`, `console`, `job`, `test` or anything [`scope`](crate::scope) was given.
    pub source: String,
    /// HTTP method, for requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// Request path, or the command or job name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// A number that groups the dumps of one request or scope.
    pub id: u64,
}

impl Context {
    /// A short title, such as `GET /posts` or `console send:mail`.
    #[must_use]
    pub fn title(&self) -> String {
        match (&self.method, &self.path) {
            (Some(m), Some(p)) => format!("{m} {p}"),
            (None, Some(p)) => format!("{} {p}", self.source),
            _ => self.source.clone(),
        }
    }
}

/// One dump.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dump {
    /// What it is.
    pub kind: Kind,
    /// The label: the expression text for `dump!(x)`, or the one given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// A colour tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// The Rust type, for values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
    /// The printed value or message.
    pub text: String,
    /// The value as JSON, for [`Kind::Json`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
    /// Source file of the call, with `/` separators.
    pub file: String,
    /// The absolute path of [`file`](Self::file) on the app's machine, for editor links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Line of the call.
    pub line: u32,
    /// Column of the call.
    pub column: u32,
    /// Request, command or job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Context>,
    /// Milliseconds since the Unix epoch.
    pub time_ms: u64,
    /// The process id, to tell apps apart when several send to one server.
    pub pid: u32,
}

impl Dump {
    /// A dump of `kind` with `text`, at a source location, with the current context.
    #[must_use]
    pub fn new(kind: Kind, text: impl Into<String>, file: &str, line: u32, column: u32) -> Self {
        Self {
            kind,
            label: None,
            color: None,
            type_name: None,
            text: text.into(),
            value: None,
            file: file.replace('\\', "/"),
            path: absolute(file),
            line,
            column,
            context: crate::context::current(),
            time_ms: now_ms(),
            pid: std::process::id(),
        }
    }

    /// `file:line`.
    #[must_use]
    pub fn location(&self) -> String {
        format!("{}:{}", self.file, self.line)
    }

    /// Whether `needle` appears (case-insensitive) in the text, label, type, file or context.
    #[must_use]
    pub fn contains(&self, needle: &str) -> bool {
        let needle = needle.to_lowercase();
        let ctx = self.context.as_ref().map(Context::title);
        [
            Some(self.text.as_str()),
            self.label.as_deref(),
            self.type_name.as_deref(),
            Some(self.file.as_str()),
            ctx.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|s| s.to_lowercase().contains(&needle))
    }
}

fn absolute(file: &str) -> Option<String> {
    let p = std::path::Path::new(file);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(p)
    };
    Some(abs.display().to_string().replace('\\', "/"))
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// `HH:MM:SS` (UTC) of a Unix time in milliseconds.
#[must_use]
pub fn clock(time_ms: u64) -> String {
    let s = (time_ms / 1000) % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Which dumps to keep: by kind, label and text. Empty parts keep everything.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    /// Keep only these kinds.
    pub kinds: Vec<Kind>,
    /// Keep only dumps whose label contains one of these.
    pub labels: Vec<String>,
    /// Keep only dumps that contain this text anywhere ([`Dump::contains`]).
    pub grep: Option<String>,
}

impl Filter {
    /// Whether `dump` passes.
    #[must_use]
    pub fn matches(&self, dump: &Dump) -> bool {
        (self.kinds.is_empty() || self.kinds.contains(&dump.kind))
            && (self.labels.is_empty()
                || dump
                    .label
                    .as_deref()
                    .is_some_and(|l| self.labels.iter().any(|w| l.contains(w.as_str()))))
            && self.grep.as_deref().is_none_or(|g| dump.contains(g))
    }
}
