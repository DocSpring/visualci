//! Whether this worker is shutting down: Kubernetes sends `SIGTERM` when a rollout or a scale-down replaces the pod.
//! `queue:work` then stops taking jobs and waits for the running ones, but a large build's run can take far longer than
//! the pod's grace period, and a run killed part-way leaves its build until its hold lapses and the sweep runs it again.
//! A run that sees [`stopping`] stops between snapshots instead, releases the build and queues it again at once, so
//! another worker processes it straight away.

use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

static STOPPING: AtomicBool = AtomicBool::new(false);
static WATCHING: Once = Once::new();

/// Start listening for `SIGTERM`, once per process. Called by the jobs that check [`stopping`], so only queue workers
/// listen: a web pod's own runs (early comparisons) finish within its request's grace period. The listener runs on the
/// runtime of the first call, the worker's for the life of the process.
pub fn watch() {
    WATCHING.call_once(|| {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            match signal(SignalKind::terminate()) {
                Ok(mut terminate) => {
                    tokio::spawn(async move {
                        if terminate.recv().await.is_some() {
                            tracing::info!("SIGTERM: build runs stop between snapshots and queue their builds again");
                            STOPPING.store(true, Ordering::SeqCst);
                        }
                    });
                }
                Err(e) => tracing::warn!(error = %e, "can't listen for SIGTERM; build runs won't stop early"),
            }
        }
    });
}

/// `true` once this process has received `SIGTERM` (after [`watch`]).
pub fn stopping() -> bool {
    STOPPING.load(Ordering::SeqCst)
}

/// Forget a `SIGTERM`, so a test can run the build again in the same process.
#[doc(hidden)]
pub fn reset() {
    STOPPING.store(false, Ordering::SeqCst);
}

/// The error a run returns when it stopped for [`stopping`]; [`super::processing::run`] queues the build again.
#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the worker is shutting down; the build is queued again")
    }
}

impl std::error::Error for Stopped {}
