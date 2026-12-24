//! The `queries` feature: SQL queries and query detector findings as dumps (SQLite in memory).
#![cfg(feature = "sqlite")]

use std::time::Duration;

use laravel::db;
use laravel::testing::prelude::*;
use laravel_dump_server::{DumpServerServiceProvider, Kind, Server};

#[laravel::test]
async fn queries_and_findings_reach_the_server() {
    let server = Server::bind("127.0.0.1:0").await.unwrap();
    let mut rx = server.subscribe();
    let port = server.local_addr().port().to_string();
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(DumpServerServiceProvider);
        })
        .with_envs([
            ("DB_CONNECTION", "sqlite"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("DUMP_SERVER_ENABLED", "true"),
            ("DUMP_SERVER_PORT", port.as_str()),
            ("DUMP_SERVER_FALLBACK", "none"),
        ])
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/loop", async || {
                    let mut sum = 0_i64;
                    for id in 1..=3_i64 {
                        sum += db::query!("SELECT {id} AS id")
                            .scalar::<i64>()
                            .await
                            .unwrap()
                            .unwrap();
                    }
                    format!("{sum}")
                });
            });
        })
        .create();

    app.get("/loop").await.assert_ok();
    laravel_dump_server::flush(Duration::from_secs(2));

    let mut kinds = Vec::new();
    while let Ok(Ok(d)) = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await {
        kinds.push(d.kind);
        if d.kind == Kind::Finding {
            assert!(d.text.contains("SELECT"), "{}", d.text);
            assert_eq!(d.context.unwrap().path.as_deref(), Some("/loop"));
            break;
        }
    }
    assert_eq!(
        kinds.iter().filter(|k| **k == Kind::Query).count(),
        3,
        "{kinds:?}"
    );
    assert_eq!(kinds.last(), Some(&Kind::Finding));
}
