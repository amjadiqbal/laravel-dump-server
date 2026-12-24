// Run inside a fresh laravel/rust skeleton app with the packaged crate installed.
use std::time::Duration;

use laravel::testing::prelude::*;
use laravel_dump_server::{Kind, Server};

#[laravel::test]
async fn dumps_from_a_route_reach_the_server() {
    let server = Server::bind("127.0.0.1:0").await.unwrap();
    let mut rx = server.subscribe();
    let port = server.local_addr().port().to_string();
    let app = app::testing::configure()
        .with_envs([
            ("DUMP_SERVER_ENABLED", "true"),
            ("DUMP_SERVER_PORT", port.as_str()),
            ("DUMP_SERVER_FALLBACK", "none"),
        ])
        .create();

    let response = app.get("/api/dumps/order").await;
    response.assert_ok();
    laravel_dump_server::flush(Duration::from_secs(2));

    let first = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
    let second = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
    assert_eq!(first.kind, Kind::Dump);
    assert_eq!(first.text, "42");
    assert!(first.file.contains("src/routes/dumps.rs"), "{}", first.file);
    let ctx = first.context.unwrap();
    assert_eq!(ctx.method.as_deref(), Some("GET"));
    assert_eq!(ctx.path.as_deref(), Some("/api/dumps/order"));
    assert_eq!(second.kind, Kind::Json);
    assert_eq!(second.value.unwrap()["total"], 42);

    let out = app.command("dump-server --format=xml --port 0").await;
    out.assert_exit_code(2);
}
