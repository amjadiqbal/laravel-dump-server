//! The query feed: every SQL query, and the query detector's findings per request.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use laravel::db::QueryInfo;
use laravel_query_detector::{Query, Report};

use crate::dump::{Dump, Kind};

static QUERIES: AtomicBool = AtomicBool::new(true);
static FINDINGS: AtomicBool = AtomicBool::new(true);

tokio::task_local! {
    static SEEN: Arc<Mutex<Vec<Query>>>;
}

pub(crate) fn configure(queries: bool, findings: bool) {
    QUERIES.store(queries, Ordering::Relaxed);
    FINDINGS.store(findings, Ordering::Relaxed);
}

/// The `laravel::db::listen` callback.
pub(crate) fn record(info: &QueryInfo) {
    let loc = info.location;
    let elapsed = Duration::from(info.elapsed);
    let query = Query {
        sql: info.sql.clone(),
        connection: info.connection.clone(),
        file: loc.file().replace('\\', "/"),
        line: loc.line(),
        column: loc.column(),
        elapsed,
        values: info.bindings.iter().map(|b| b.value.clone()).collect(),
    };
    if QUERIES.load(Ordering::Relaxed) && crate::enabled() {
        let mut d = Dump::new(
            Kind::Query,
            query.sql.clone(),
            &query.file,
            query.line,
            query.column,
        );
        d.label = Some(format!(
            "{:.2} ms · {}",
            elapsed.as_secs_f64() * 1000.0,
            query.connection
        ));
        crate::send(d);
    }
    let _ = SEEN.try_with(|seen| {
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(query);
    });
}

/// Run a request and send the detector's findings for its queries.
pub(crate) async fn scoped<F: Future>(future: F) -> F::Output {
    if !FINDINGS.load(Ordering::Relaxed) {
        return future.await;
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let out = SEEN.scope(seen.clone(), future).await;
    let queries = std::mem::take(&mut *seen.lock().unwrap_or_else(PoisonError::into_inner));
    let report = Report::build_with(&queries, &laravel_query_detector::rules());
    if report.has_findings() {
        let mut d = Dump::new(Kind::Finding, report.to_string(), file!(), line!(), 0);
        if let Some(first) = queries.first() {
            d.file.clone_from(&first.file);
            d.line = first.line;
        }
        d.label = Some(format!("query detector · {} queries", queries.len()));
        d.color = Some(crate::Color::Red);
        crate::send(d);
    }
    out
}
