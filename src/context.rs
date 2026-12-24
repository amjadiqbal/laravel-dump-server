//! Which request, command or job a dump belongs to.

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::dump::Context;

tokio::task_local! {
    static CONTEXT: Context;
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A fresh group number.
pub(crate) fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// The context of the running task, if any.
pub(crate) fn current() -> Option<Context> {
    CONTEXT.try_with(Clone::clone).ok()
}

/// Run `future` with `context` attached to its dumps.
pub async fn with<F: Future>(context: Context, future: F) -> F::Output {
    CONTEXT.scope(context, future).await
}

/// Run `future` (a command, job or scheduled task) and group its dumps under `source name`,
/// such as `scope("job", "SendInvoice", work)`. HTTP requests get this from the middleware.
pub async fn scope<F: Future>(source: &str, name: &str, future: F) -> F::Output {
    with(
        Context {
            source: source.to_owned(),
            method: None,
            path: Some(name.to_owned()),
            id: next_id(),
        },
        future,
    )
    .await
}
