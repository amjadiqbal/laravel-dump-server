//! The provider, middleware and command in a real Laravel Rust test application.

use std::time::Duration;

use laravel::testing::prelude::*;
use laravel_dump_server::{DumpServerServiceProvider, Kind, Server, dump};

#[laravel::test]
async fn requests_send_dumps_with_their_context() {
    let server = Server::bind("127.0.0.1:0").await.unwrap();
    let mut rx = server.subscribe();
    let port = server.local_addr().port().to_string();
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(DumpServerServiceProvider);
        })
        .with_envs([
            ("DUMP_SERVER_ENABLED", "true"),
            ("DUMP_SERVER_PORT", port.as_str()),
            ("DUMP_SERVER_FALLBACK", "none"),
        ])
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/posts", async || {
                    let n = dump!(3 * 7);
                    format!("posts {n}")
                });
            });
        })
        .create();

    let response = app.get("/posts").await;
    response.assert_ok();
    assert_eq!(response.text(), "posts 21");
    laravel_dump_server::flush(Duration::from_secs(2));

    let d = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("a dump reaches the server")
        .unwrap();
    assert_eq!(d.kind, Kind::Dump);
    assert_eq!(d.text, "21");
    let ctx = d.context.unwrap();
    assert_eq!(ctx.source, "http");
    assert_eq!(ctx.method.as_deref(), Some("GET"));
    assert_eq!(ctx.path.as_deref(), Some("/posts"));

    // The command is registered and checks its options before listening.
    let out = app.command("dump-server --format=xml --port 0").await;
    out.assert_exit_code(2);
    out.assert_error_output_contains("unknown format `xml`");
    let out = app.command("dump-server --only=dump,nope --port 0").await;
    out.assert_exit_code(2);
    out.assert_error_output_contains("unknown kind `nope`");
}
