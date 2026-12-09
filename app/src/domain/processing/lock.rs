//! One processing run per build at a time: the advisory lock short transactions take ([`lock()`]), and the held,
//! heartbeat-renewed lock a whole run takes ([`exclusive`]), with the retries a run gets before it gives up.

use super::*;

/// Hold the build's advisory lock until the transaction ends. Only short transactions take it: charging, concluding,
/// and reviews, which must not interleave with a conclusion. A whole processing run holds [`exclusive`] instead.
///
/// # Errors
/// On a database error.
pub async fn lock(build_id: i64) -> laravel::Result<()> {
    // 1447249201 is "VCI1": a namespace for VisualCI's build locks.
    db::query!("SELECT pg_advisory_xact_lock(1447249201, ({build_id} % 2147483647)::int)").select().await?;
    Ok(())
}

/// How long [`exclusive`] holds a build without hearing from its run. A live run renews it every
/// [`HEARTBEAT_SECONDS`]; a run that ends releases it, and one whose worker was killed (a deploy, an out-of-memory
/// kill) stops renewing it, so the build is free again within this time and the sweep runs it again. (A lock held for a
/// whole run's timeout kept a killed run's build stuck for 20 minutes.)
pub const HOLD_SECONDS: i64 = 60;

/// How often a run renews its hold on the build.
const HEARTBEAT_SECONDS: u64 = 15;

/// How long the note to run a build again lasts ([`run`]): longer than any run.
pub(super) const AGAIN_MINUTES: i64 = 20;

/// How long a processing job waits for another run of the same build. Then it leaves that run a note to process the
/// build again when it's done ([`exclusive`]), rather than hold a worker while it waits.
pub const JOB_WAIT_SECONDS: i64 = 10;

/// How many runs of a build may die before it fails (`ProcessBuild`'s tries): a build whose runs keep killing their
/// worker (out of memory, VISUALCI-PROD-SERVER-6) fails saying so, rather than retrying for ever or failing with the
/// queue's "attempted more than its tries allow".
pub const RUNS: u32 = 3;

/// What `ProcessBuild` does past its [`RUNS`] tries ([`give_up`]).
#[derive(Debug, PartialEq, Eq)]
pub enum GaveUp {
    /// Its runs' workers died: the build failed with this error, which the job fails with too.
    Died(String),
    /// Its tries ran out without a worker dying (errors before the run took the build, such as the database being
    /// down): the build is left processing for the sweep to run again, as it was before the tries counted deaths, and
    /// the job fails with this error.
    Tries(String),
    /// Nothing to do: the build isn't processing any more, or another run is processing it now.
    Nothing,
}

/// The try past [`RUNS`]: fail the build when its runs' workers died ([`note_run_start`]), saying so; otherwise leave it
/// for the sweep. Waits [`JOB_WAIT_SECONDS`] for the build, as [`run`] does: a dead run's hold may not have lapsed yet.
///
/// # Errors
/// On a database or cache error.
pub async fn give_up(build_id: i64) -> laravel::Result<GaveUp> {
    // Under the build's processing lock: a run another job started meanwhile is live, and is left to finish.
    let out = exclusive(build_id, JOB_WAIT_SECONDS, || async move {
        let Some(mut build) = Build::find(build_id).await? else { return Ok(GaveUp::Nothing) };
        if build.state != "processing" {
            return Ok(GaveUp::Nothing);
        }
        let mut died = laravel::cache::get::<i64>(&died_key(build_id)).await?.unwrap_or(0);
        // The last run's mark, if it stays (a run the outage stopped clears its own): it died too, holding no build.
        if crate::domain::run_marks::left_by_dead_run(build_id).await? {
            died += 1;
        }
        if died == 0 {
            return Ok(GaveUp::Tries(format!(
                "processing build #{} was tried more than its {RUNS} tries allow, without a worker dying: it's left \
                 processing for the sweep",
                build.number
            )));
        }
        laravel::cache::forget(&running_key(build_id)).await?;
        laravel::cache::forget(&died_key(build_id)).await?;
        let message = died_message(build.number, died);
        let error = Some(message.clone());
        update!(build { state: "failed", error }).await?;
        Ok(GaveUp::Died(message))
    })
    .await;
    let gave_up = match out {
        Err(e) if e.is::<laravel::cache::LockTimeout>() => return Ok(GaveUp::Nothing),
        other => other?,
    };
    if matches!(gave_up, GaveUp::Died(_)) {
        Box::pin(crate::events::BuildChanged { build_id }.dispatch().into_future()).await?;
    }
    Ok(gave_up)
}

/// The note a job leaves when another run holds the build: run it again once that run is done.
pub(super) fn again_key(build_id: i64) -> String {
    format!("builds.process-again:{build_id}")
}

/// Run `work` while holding the build's processing lock, waiting up to `wait_seconds` for it (0 tries once): one
/// worker (or one early comparison, or the demo reset) works on a build at a time. The lock is a row in the cache
/// store, taken and released in statements of their own, so the work runs outside any transaction: its downloads,
/// decoding and diffing hold no database connection and no row locks, and its writes commit as they go (an upload
/// registering the same blob never waits for a run). Released when `work` ends, fails or is dropped. After releasing
/// it, a job that gave up waiting meanwhile is queued again.
///
/// # Errors
/// [`laravel::cache::LockTimeout`] when another run holds the build for longer than `wait_seconds`, or `work`'s error.
pub async fn exclusive<T, F, Fut>(build_id: i64, wait_seconds: i64, work: F) -> laravel::Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = laravel::Result<T>>,
{
    let timing = Hold { seconds: HOLD_SECONDS, heartbeat: std::time::Duration::from_secs(HEARTBEAT_SECONDS) };
    boxed(|| exclusive_with(build_id, wait_seconds, timing, work)).await
}

/// How long [`exclusive`] holds a build, and how often it renews the hold. Tests use shorter ones.
#[derive(Clone, Copy, Debug)]
pub struct Hold {
    pub seconds: i64,
    pub heartbeat: std::time::Duration,
}

/// The name of a build's processing lock ([`exclusive`]).
fn processing_lock_name(build_id: i64) -> String {
    format!("builds.process:{build_id}")
}

/// A build's processing lock, to see whether a run holds it.
pub(super) fn processing_lock(build_id: i64) -> laravel::Result<laravel::cache::Lock> {
    use laravel::time::ToSpan;
    laravel::cache::lock(&processing_lock_name(build_id), 1.seconds())
}

/// [`exclusive`] with its timing given.
///
/// # Errors
/// As [`exclusive`].
pub async fn exclusive_with<T, F, Fut>(build_id: i64, wait_seconds: i64, hold: Hold, work: F) -> laravel::Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = laravel::Result<T>>,
{
    use laravel::time::ToSpan;
    let lock = laravel::cache::lock(&processing_lock_name(build_id), hold.seconds.seconds())?;
    // `work` and the lock's own futures go on the heap. Each layer of the lock (waiting, holding, releasing) is generic
    // over the work's future, and in a debug build each one's poll frame holds copies of it: an early comparison's
    // layers came to about 800 KB of stack, so a test running one overflowed the test thread's 2 MiB once Project
    // grew (tests/processing.rs, a_stored_config_that_no_longer_validates_fails_the_build_and_names_the_field, now runs
    // on 1.75 MiB to keep that margin).
    let out = Box::pin(lock.block(wait_seconds.seconds()).get(|| async {
        // Renew the hold while the work runs, so it lapses soon after a killed worker stops renewing it.
        let heartbeat = async {
            loop {
                tokio::time::sleep(hold.heartbeat).await;
                match lock.refresh().await {
                    Ok(true) => {}
                    Ok(false) => tracing::warn!(build_id, "the build's processing lock lapsed during a run"),
                    Err(e) => tracing::warn!(build_id, error = %e, "renewing the build's processing lock failed"),
                }
            }
        };
        let mut work = Box::pin(work());
        tokio::pin!(heartbeat);
        loop {
            tokio::select! {
                out = &mut work => break out,
                _ = &mut heartbeat => {}
            }
        }
    }))
    .await;
    if !matches!(&out, Err(e) if e.is::<laravel::cache::LockTimeout>())
        && laravel::cache::pull::<bool>(&again_key(build_id)).await?.is_some()
    {
        Box::pin(crate::jobs::process_build::ProcessBuild { build_id }.dispatch().into_future()).await?;
    }
    out
}
