//! Turning dumps into terminal text and HTML.

use std::fmt::Write as _;

use crate::dump::{Dump, Kind, clock};

/// One dump as terminal text, with ANSI colours when `color` is set.
#[must_use]
pub fn terminal(dump: &Dump, color: bool) -> String {
    let paint = |code: &str, s: &str| {
        if color {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_owned()
        }
    };
    let mut out = String::new();
    let title = dump
        .context
        .as_ref()
        .map_or_else(|| "-".to_owned(), |c| format!("{} #{}", c.title(), c.id));
    let _ = writeln!(
        out,
        "{} {} {} {}",
        paint("90", &clock(dump.time_ms)),
        paint("1;36", &title),
        paint("90", &format!("{}:{}", dump.location(), dump.column)),
        paint("90", &format!("pid {}", dump.pid)),
    );
    let tag = dump
        .color
        .map_or_else(|| kind_color(dump.kind), |c| c.ansi());
    let mut head = format!("[{}]", dump.kind);
    if let Some(label) = &dump.label {
        let _ = write!(head, " {label}");
    }
    if let Some(ty) = &dump.type_name {
        let _ = write!(head, " : {ty}");
    }
    let _ = writeln!(out, "{}", paint(&format!("1;{tag}"), &head));
    out.push_str(&dump.text);
    out
}

fn kind_color(kind: Kind) -> &'static str {
    match kind {
        Kind::Dump | Kind::Json => "32",
        Kind::Message => "34",
        Kind::Measure => "35",
        Kind::Query => "33",
        Kind::Finding | Kind::Die => "31",
    }
}

/// Escape text for HTML.
#[must_use]
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// An editor link for a file and line: `vscode`, `cursor`, `zed`, `phpstorm`, `idea`,
/// `sublime`, or a template with `{file}` and `{line}`.
#[must_use]
pub fn editor_link(editor: &str, file: &str, line: u32) -> String {
    let template = match editor.trim().to_ascii_lowercase().as_str() {
        "vscode" | "code" => "vscode://file/{file}:{line}",
        "cursor" => "cursor://file/{file}:{line}",
        "zed" => "zed://file/{file}:{line}",
        "phpstorm" => "phpstorm://open?file={file}&line={line}",
        "idea" | "rustrover" => "idea://open?file={file}&line={line}",
        "sublime" | "subl" => "subl://open?url=file://{file}&line={line}",
        _ => editor,
    };
    template
        .replace("{file}", file)
        .replace("{line}", &line.to_string())
}

const STYLE: &str = r"
:root{color-scheme:dark;--bg:#0b0d12;--card:#141821;--line:#232a36;--muted:#8b95a7;--text:#e6e9ef;--accent:#38bdf8}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:14px/1.5 ui-sans-serif,system-ui,sans-serif}
header{position:sticky;top:0;z-index:2;display:flex;gap:.75rem;align-items:center;flex-wrap:wrap;padding:.75rem 1rem;background:var(--bg);border-bottom:1px solid var(--line)}
header h1{font-size:15px;margin:0 .5rem 0 0}header input,header select,header button{font:inherit;color:var(--text);background:var(--card);border:1px solid var(--line);border-radius:6px;padding:.4rem .6rem;min-height:36px}
header button{cursor:pointer}header button:focus-visible,header input:focus-visible,header select:focus-visible{outline:2px solid var(--accent);outline-offset:1px}
main{padding:1rem;display:grid;gap:.75rem}.empty{color:var(--muted);padding:3rem 1rem;text-align:center}
.dump{background:var(--card);border:1px solid var(--line);border-left:4px solid var(--tag,#22c55e);border-radius:8px;overflow:hidden}
.meta{display:flex;gap:.75rem;flex-wrap:wrap;padding:.5rem .75rem;color:var(--muted);font-size:12px;border-bottom:1px solid var(--line)}
.meta b{color:var(--text)}.meta a{color:var(--accent)}.kind{text-transform:uppercase;letter-spacing:.04em;color:var(--tag,#22c55e);font-weight:600}
pre{margin:0;padding:.75rem;overflow:auto;font:13px/1.45 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:pre-wrap;word-break:break-word}
";

/// The start of a self-contained HTML dump file.
#[must_use]
pub fn html_header() -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Dumps</title><style>{STYLE}</style></head><body><header><h1>Dumps</h1></header><main>\n"
    )
}

/// One dump as an HTML card.
#[must_use]
pub fn html_dump(dump: &Dump, editor: Option<&str>) -> String {
    let tag = dump.color.map_or(kind_css(dump.kind), |c| c.css());
    let mut meta = format!(
        "<span class=\"kind\">{}</span><span>{}</span>",
        dump.kind,
        clock(dump.time_ms)
    );
    if let Some(c) = &dump.context {
        let _ = write!(meta, "<b>{} #{}</b>", escape(&c.title()), c.id);
    }
    if let Some(label) = &dump.label {
        let _ = write!(meta, "<b>{}</b>", escape(label));
    }
    if let Some(ty) = &dump.type_name {
        let _ = write!(meta, "<span>{}</span>", escape(ty));
    }
    let loc = escape(&dump.location());
    match (editor, &dump.path) {
        (Some(e), Some(p)) => {
            let _ = write!(
                meta,
                "<a href=\"{}\">{loc}</a>",
                escape(&editor_link(e, p, dump.line))
            );
        }
        _ => {
            let _ = write!(meta, "<span>{loc}</span>");
        }
    }
    format!(
        "<section class=\"dump\" style=\"--tag:{tag}\"><div class=\"meta\">{meta}</div><pre>{}</pre></section>\n",
        escape(&dump.text)
    )
}

fn kind_css(kind: Kind) -> &'static str {
    match kind {
        Kind::Dump | Kind::Json => "#22c55e",
        Kind::Message => "#3b82f6",
        Kind::Measure => "#a855f7",
        Kind::Query => "#eab308",
        Kind::Finding | Kind::Die => "#ef4444",
    }
}

/// The live viewer page. It reads `/events` (server-sent events) and builds cards with
/// `textContent`, so dumped text is never parsed as HTML.
#[must_use]
pub fn viewer_page(editor: Option<&str>) -> String {
    let editor = serde_json::to_string(&editor).unwrap_or_else(|_| "null".into());
    let kinds = Kind::ALL
        .iter()
        .map(|k| format!("<option value=\"{k}\">{k}</option>"))
        .collect::<String>();
    format!(
        r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Dump server</title><style>{STYLE}</style></head><body>
<header><h1>Dump server</h1>
<label>Search <input id="q" type="search" placeholder="text, label, file, path" autocomplete="off"></label>
<label>Kind <select id="kind"><option value="">all</option>{kinds}</select></label>
<button id="pause" type="button" aria-pressed="false">Pause</button><button id="clear" type="button">Clear</button>
<span id="status" role="status" aria-live="polite">connecting…</span></header>
<main id="list"><p class="empty" id="empty">No dumps yet. Call <code>dump!(value)</code> in your app.</p></main>
<script>
const EDITOR={editor};const COLORS={{red:"#ef4444",green:"#22c55e",blue:"#3b82f6",yellow:"#eab308",purple:"#a855f7",gray:"#9ca3af"}};
const KIND={{dump:"#22c55e",json:"#22c55e",message:"#3b82f6",measure:"#a855f7",query:"#eab308",finding:"#ef4444",die:"#ef4444"}};
const list=document.getElementById("list"),q=document.getElementById("q"),kind=document.getElementById("kind"),st=document.getElementById("status"),empty=document.getElementById("empty");
let paused=false,all=[];
function link(e,f,l){{const t={{vscode:"vscode://file/{{file}}:{{line}}",cursor:"cursor://file/{{file}}:{{line}}",zed:"zed://file/{{file}}:{{line}}",phpstorm:"phpstorm://open?file={{file}}&line={{line}}",idea:"idea://open?file={{file}}&line={{line}}",sublime:"subl://open?url=file://{{file}}&line={{line}}"}}[e]||e;return t.replace("{{file}}",f).replace("{{line}}",l)}}
function clock(ms){{return new Date(ms).toLocaleTimeString()}}
function hay(d){{return[d.text,d.label,d.type_name,d.file,d.context&&((d.context.method||d.context.source)+" "+(d.context.path||""))].join(" ").toLowerCase()}}
function show(d){{const n=q.value.trim().toLowerCase();return(!kind.value||d.kind===kind.value)&&(!n||hay(d).includes(n))}}
function card(d){{const s=document.createElement("section");s.className="dump";s.style.setProperty("--tag",(d.color&&COLORS[d.color])||KIND[d.kind]);
const m=document.createElement("div");m.className="meta";const add=(tag,txt,cls)=>{{const e=document.createElement(tag);e.textContent=txt;if(cls)e.className=cls;m.appendChild(e);return e}};
add("span",d.kind,"kind");add("span",clock(d.time_ms));if(d.context)add("b",(d.context.method?d.context.method+" ":d.context.source+" ")+(d.context.path||"")+" #"+d.context.id);
if(d.label)add("b",d.label);if(d.type_name)add("span",d.type_name);const loc=d.file+":"+d.line;
if(EDITOR&&d.path){{const a=add("a",loc);a.href=link(EDITOR,d.path,d.line)}}else add("span",loc);
const p=document.createElement("pre");p.textContent=d.text;s.append(m,p);s.hidden=!show(d);return s}}
function render(){{for(const[i,el]of[...list.querySelectorAll(".dump")].entries())el.hidden=!show(all[all.length-1-i]);}}
q.addEventListener("input",render);kind.addEventListener("change",render);
document.getElementById("clear").onclick=()=>{{all=[];list.querySelectorAll(".dump").forEach(e=>e.remove());empty.hidden=false}};
const pb=document.getElementById("pause");pb.onclick=()=>{{paused=!paused;pb.textContent=paused?"Resume":"Pause";pb.setAttribute("aria-pressed",paused)}};
const es=new EventSource("/events");es.onopen=()=>st.textContent="live";es.onerror=()=>st.textContent="reconnecting…";
es.onmessage=e=>{{if(paused)return;const d=JSON.parse(e.data);all.push(d);empty.hidden=true;list.insertBefore(card(d),list.firstChild.nextSibling)}};
</script></body></html>"##
    )
}
