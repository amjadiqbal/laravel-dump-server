//! The client talking to a real server over TCP, the outputs, the viewer and the fallback.

use std::io::{Read as _, Write as _};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel_dump_server::{
    Color, Fallback, Filter, Format, Kind, Printer, Server, Settings, configure, dump, dumper,
    flush, scope,
};

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Buf {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

fn get(addr: std::net::SocketAddr, path: &str, max: usize) -> String {
    let mut s = std::net::TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nhost: x\r\n\r\n").unwrap();
    let mut out = Vec::new();
    let mut buf = [0; 4096];
    while out.len() < max {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// One test, because the client settings are global to the process.
#[tokio::test(flavor = "multi_thread")]
async fn end_to_end() {
    let server = Server::bind("127.0.0.1:0").await.unwrap();
    let mut rx = server.subscribe();
    configure(Settings {
        enabled: true,
        addr: server.local_addr().to_string(),
        fallback: Fallback::None,
    });

    scope("console", "import:users", async {
        dump!(vec![1, 2, 3]);
        dumper!()
            .label("<b>user</b>")
            .color(Color::Green)
            .message("a & b");
    })
    .await;
    flush(Duration::from_secs(2));

    let a = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    let b = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(a.kind, Kind::Dump);
    assert!(a.text.contains("1,\n"));
    assert_eq!(a.context.as_ref().unwrap().title(), "console import:users");
    assert_eq!(b.text, "a & b");
    assert_eq!(server.recent().len(), 2);

    // Outputs and filters.
    let buf = Buf::default();
    let mut cli = Printer::new(Format::Cli, Filter::default(), Box::new(buf.clone()));
    cli.print(&a).unwrap();
    assert!(buf.text().contains("console import:users"));
    assert!(buf.text().contains("tests/server.rs"));
    assert!(!buf.text().contains('\x1b'));

    let html = Buf::default();
    let mut p = Printer::new(Format::Html, Filter::default(), Box::new(html.clone()))
        .editor(Some("vscode".into()));
    p.print(&a).unwrap();
    p.print(&b).unwrap();
    let h = html.text();
    assert_eq!(h.matches("<!doctype html>").count(), 1);
    assert!(h.contains("&lt;b&gt;user&lt;/b&gt;") && h.contains("a &amp; b"));
    assert!(!h.contains("<b>user</b>"));
    assert!(h.contains("vscode://file/"));

    let json = Buf::default();
    let only_messages = Filter {
        kinds: vec![Kind::Message],
        ..Filter::default()
    };
    let mut j = Printer::new(Format::Json, only_messages, Box::new(json.clone()));
    assert!(!j.print(&a).unwrap());
    assert!(j.print(&b).unwrap());
    let back: laravel_dump_server::Dump = serde_json::from_str(json.text().trim()).unwrap();
    assert_eq!(back, b);

    let grep = Filter {
        grep: Some("IMPORT:users".into()),
        ..Filter::default()
    };
    assert!(grep.matches(&a));
    let labels = Filter {
        labels: vec!["nope".into()],
        ..Filter::default()
    };
    assert!(!labels.matches(&b));

    // HTML file output appends and keeps one header.
    let dir = std::env::temp_dir().join(format!("lds-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("dumps.html");
    let _ = std::fs::remove_file(&file);
    Printer::to_file(Format::Html, Filter::default(), &file)
        .unwrap()
        .print(&a)
        .unwrap();
    Printer::to_file(Format::Html, Filter::default(), &file)
        .unwrap()
        .print(&b)
        .unwrap();
    let saved = std::fs::read_to_string(&file).unwrap();
    assert_eq!(saved.matches("<!doctype html>").count(), 1);
    assert_eq!(saved.matches("class=\"dump\"").count(), 2);

    // The live viewer.
    let web = server.serve_viewer("127.0.0.1:0", None).await.unwrap();
    let page = tokio::task::spawn_blocking(move || get(web, "/", 1 << 20))
        .await
        .unwrap();
    assert!(page.starts_with("HTTP/1.1 200"));
    assert!(page.contains("<title>Dump server</title>") && page.contains("EventSource"));
    let list = tokio::task::spawn_blocking(move || get(web, "/dumps.json", 1 << 20))
        .await
        .unwrap();
    assert!(list.contains("import:users"));
    let events = tokio::task::spawn_blocking(move || get(web, "/events", 600))
        .await
        .unwrap();
    assert!(events.contains("text/event-stream") && events.contains("data: {"));
    let missing = tokio::task::spawn_blocking(move || get(web, "/nope", 4096))
        .await
        .unwrap();
    assert!(missing.starts_with("HTTP/1.1 404"));

    // Server gone: dumps don't block or panic.
    let addr = server.local_addr();
    drop(server);
    configure(Settings {
        enabled: true,
        addr: addr.to_string(),
        fallback: Fallback::None,
    });
    let start = std::time::Instant::now();
    for i in 0..50 {
        dump!(i);
    }
    flush(Duration::from_secs(3));
    assert!(start.elapsed() < Duration::from_secs(3));

    // Disabled: nothing is formatted or sent, the value still comes back.
    configure(Settings {
        enabled: false,
        addr: addr.to_string(),
        fallback: Fallback::Stderr,
    });
    assert_eq!(dump!(9), 9);
}
