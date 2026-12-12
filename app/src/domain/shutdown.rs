//! Whether this worker is shutting down: Kubernetes sends `SIGTERM` when a rollout or a scale-down replaces the pod.
//! `queue:work` then stops taking jobs and waits for the running ones, but a large build's run can take far longer than
//! the pod's grace period, and a run killed part-way leaves its build until its hold lapses and the sweep runs it again.
//! A run that sees [`stopping`] stops between snapshots instead, releases the build and queues it again at once, so
//! another worker processes it from the start.
//!
//! Starting again throws the run's work away, and on 6 Dec 2026 two rollouts two minutes apart restarted a 3,957-snapshot
//! build twice (a run of 1.5–2.5 minutes, the workers rolled 11 times in two hours). So a run first gets
//! `VISUALCI_FINISH_RUNS_WITHIN_SECONDS` (0 by default) after `SIGTERM` to finish: most builds do, and only a longer one
//! stops. The worker pods' `terminationGracePeriodSeconds` must exceed it, with room for the stop and the queueing.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};

static STOPPING: AtomicBool = AtomicBool::new(false);
static WATCHING: Once = Once::new();
/// When `SIGTERM` arrived.
static TERMINATED_AT: OnceLock<Instant> = OnceLock::new();
/// How long after `SIGTERM` a run may go on, in seconds; `u64::MAX` until read from the environment.
static FINISH_WITHIN: AtomicU64 = AtomicU64::new(u64::MAX);

/// Start listening for `SIGTERM`, once per process. Called by the jobs that check [`stopping`], so only queue workers
/// listen: a web pod's own runs (early comparisons) finish within its request's grace period. The listener runs on the
/// runtime of the first call, the worker's for the life of the process.
pub fn watch() {
    WATCHING.call_once(|| {
        // Read here, in the job: the listener below runs outside the application, where `laravel::config()` panics
        // (VISUALCI-PROD-SERVER-A: every worker's SIGTERM, 6 Dec 2026, so runs never got their time to finish).
        let within = finish_within();
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            match signal(SignalKind::terminate()) {
                Ok(mut terminate) => {
                    tokio::spawn(async move {
                        if terminate.recv().await.is_some() {
                            let _ = TERMINATED_AT.set(Instant::now());
                            tracing::info!(
                                finish_within_seconds = within.as_secs(),
                                "SIGTERM: build runs not finished by then stop between snapshots and queue their builds again"
                            );
                            STOPPING.store(true, Ordering::SeqCst);
                        }
                    });
                }
                Err(e) => tracing::warn!(error = %e, "can't listen for SIGTERM; build runs won't stop early"),
            }
        }
    });
}

/// `true` once this process has received `SIGTERM` (after [`watch`]) and the time a run gets to finish has passed.
pub fn stopping() -> bool {
    STOPPING.load(Ordering::SeqCst) && TERMINATED_AT.get().is_none_or(|at| at.elapsed() >= finish_within())
}

/// `true` once this process has received `SIGTERM`, whether or not runs must stop yet.
pub fn terminated() -> bool {
    STOPPING.load(Ordering::SeqCst)
}

/// Resolves once this process receives `SIGTERM`, for a web process's long streams. An MCP listen ends then, so the
/// rollout's graceful shutdown sees its request finish, rather than cutting it off when the grace period runs out and
/// cancelling its response mid-send (VISUALCI-PROD-SERVER-T). Unlike [`watch`], it stops no build run. Where `SIGTERM`
/// can't be heard, it never resolves.
pub async fn sigterm() {
    static RECEIVED: OnceLock<tokio::sync::watch::Receiver<bool>> = OnceLock::new();
    let mut received = RECEIVED.get_or_init(hear_sigterm).clone();
    if received.wait_for(|got| *got).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// The listener behind [`sigterm`], started once, on the runtime of the first call (a web process's, for its life).
fn hear_sigterm() -> tokio::sync::watch::Receiver<bool> {
    let (heard, received) = tokio::sync::watch::channel(false);
    #[cfg(unix)]
    match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        // A bare task is enough: it only waits for the signal, and needs no app context.
        Ok(mut terminate) => {
            tokio::spawn(async move {
                if terminate.recv().await.is_some() {
                    let _ = heard.send(true);
                }
            });
        }
        Err(e) => {
            tracing::warn!(error = %e, "can't listen for SIGTERM; MCP listen streams run until shutdown cuts them off")
        }
    }
    #[cfg(not(unix))]
    drop(heard);
    received
}

/// How long a run may go on after `SIGTERM`: `VISUALCI_FINISH_RUNS_WITHIN_SECONDS` (`config::Processing`).
/// Runs check between snapshots, so the pod's grace beyond this must cover one snapshot's comparison and the queueing.
fn finish_within() -> Duration {
    let mut seconds = FINISH_WITHIN.load(Ordering::SeqCst);
    if seconds == u64::MAX {
        seconds = laravel::config().section::<crate::config::Processing>().finish_runs_within_seconds;
        FINISH_WITHIN.store(seconds, Ordering::SeqCst);
    }
    Duration::from_secs(seconds)
}

/// Set how long a run may go on after `SIGTERM`, as `VISUALCI_FINISH_RUNS_WITHIN_SECONDS` does, for a test.
#[doc(hidden)]
pub fn finish_runs_within(seconds: u64) {
    FINISH_WITHIN.store(seconds, Ordering::SeqCst);
}

/// Forget the time read from the configuration, so a test's [`watch`] reads it as a worker's does.
#[doc(hidden)]
pub fn forget_finish_time() {
    FINISH_WITHIN.store(u64::MAX, Ordering::SeqCst);
}

/// Whether the time a run gets to finish has been read, as [`watch`] does before its listener starts.
#[doc(hidden)]
pub fn finish_time_read() -> bool {
    FINISH_WITHIN.load(Ordering::SeqCst) != u64::MAX
}

/// Let runs go on again after a `SIGTERM`, so a test can run the build again in the same process. The time of that
/// `SIGTERM` stays: a later one in the same process counts from the first.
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
