//! A build's run marks (`processing`): a run that finds the mark of the run before it knows that run's worker died.
//! Moved out of `processing.rs` with the outage's handling of them (`super::outage`).

use laravel::time::ToSpan;
use serde_json::Value;

/// The mark a run leaves on its build while it works, inside `processing::exclusive`: a run that finds it there when it
/// takes the build knows the run before it never finished, and its worker died (ran out of memory, or was killed)
/// while holding the build, since a live run would still hold it. A run that ends clears it ([`RunMark::end`]), and so
/// does one whose future is dropped (the job's timeout, a panic: [`RunMark`]'s drop), so only a worker that dies
/// leaves it. Its value is the run's own token ([`RunMark::end_after_outage`]); a mark left by an older release holds
/// `true`.
pub(super) fn running_key(build_id: i64) -> String {
    format!("builds.process-running:{build_id}")
}

/// How many runs of the build died before finishing ([`running_key`]).
pub(super) fn died_key(build_id: i64) -> String {
    format!("builds.process-died:{build_id}")
}

/// The token of the last run counted as died ([`note_run_start`]), so that run can take it back.
fn counted_key(build_id: i64) -> String {
    format!("builds.process-died-run:{build_id}")
}

/// How long the marks last: longer than any run and its retries.
const RUN_MARK_HOURS: i64 = 24;

/// A run's mark on its build ([`running_key`]), from [`note_run_start`]. [`RunMark::end`] clears it when the run ends.
/// Dropped without that (the job's timeout drops the run's future, and so does a panic), it clears the mark in a task
/// of its own: the run was cut off, its worker didn't die. Only a worker that dies (out of memory, SIGKILL) runs no
/// drop, and leaves the mark for the next run to count.
#[must_use = "end the run with `RunMark::end`"]
pub struct RunMark {
    build_id: i64,
    token: String,
    context: Option<laravel::context::Context>,
}

impl RunMark {
    /// The run ended: it finished, waits for renders, stopped for a deploy, or failed and failed the build. It didn't
    /// die. `concluded`: the build is done with, so the count of runs that died starts again.
    ///
    /// # Errors
    /// On a cache error.
    pub async fn end(mut self, concluded: bool) -> laravel::Result<()> {
        self.context = None;
        laravel::cache::forget(&running_key(self.build_id)).await?;
        if concluded {
            laravel::cache::forget(&died_key(self.build_id)).await?;
        }
        Ok(())
    }

    /// The run ended for the database's outage ([`super::outage`]): not concluded, and its worker didn't die. The mark
    /// is in the database too, so this is tried until the database is back (up to [`super::outage::WAIT_SECONDS`]).
    /// Meanwhile the run's hold on the build may have lapsed and another run taken it: so the mark is cleared only
    /// while it's still this run's, and when the other run counted this one as died, the count is taken back. A mark
    /// left behind would count as a dead worker, and three would fail the build as out of memory.
    pub async fn end_after_outage(mut self) {
        let (build_id, token) = (self.build_id, Value::String(self.token.clone()));
        let clear = || {
            let token = token.clone();
            async move {
                let mark = laravel::cache::get::<Value>(&running_key(build_id)).await?;
                if mark.as_ref() == Some(&token) {
                    laravel::cache::forget(&running_key(build_id)).await?;
                } else if laravel::cache::get::<Value>(&counted_key(build_id)).await?.as_ref() == Some(&token) {
                    let died = laravel::cache::get::<i64>(&died_key(build_id)).await?.unwrap_or(0);
                    laravel::cache::put(&died_key(build_id), (died - 1).max(0), RUN_MARK_HOURS.hours()).await?;
                    laravel::cache::forget(&counted_key(build_id)).await?;
                }
                laravel::Result::Ok(())
            }
        };
        match super::outage::when_back(clear).await {
            // Done: nothing for the drop to clear.
            Ok(()) => self.context = None,
            Err(e) => tracing::warn!(build_id, error = %e, "the database stayed away: a run's mark is left"),
        }
    }
}

impl Drop for RunMark {
    fn drop(&mut self) {
        let Some(context) = self.context.take() else { return };
        let build_id = self.build_id;
        tracing::warn!(build_id, "a run processing this build was cut off (the job's timeout, or a panic)");
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        runtime.spawn(context.scope(async move {
            if let Err(e) = laravel::cache::forget(&running_key(build_id)).await {
                tracing::warn!(build_id, error = %e, "clearing a cut-off run's mark failed");
            }
        }));
    }
}

/// Note that a run took the build, while holding it (`processing::exclusive`). Returns how many runs before it died
/// without finishing, counting the one just before when it left its mark ([`running_key`]), and this run's mark.
///
/// # Errors
/// On a cache error.
pub async fn note_run_start(build_id: i64) -> laravel::Result<(i64, RunMark)> {
    let mut died = laravel::cache::get::<i64>(&died_key(build_id)).await?.unwrap_or(0);
    if let Some(mark) = laravel::cache::pull::<Value>(&running_key(build_id)).await? {
        died += 1;
        laravel::cache::put(&died_key(build_id), died, RUN_MARK_HOURS.hours()).await?;
        laravel::cache::put(&counted_key(build_id), mark, RUN_MARK_HOURS.hours()).await?;
        tracing::warn!(
            build_id,
            died,
            "the previous run processing this build never finished: its worker ran out of memory or was killed"
        );
    }
    let token = laravel::str::uuid7().to_string();
    laravel::cache::put(&running_key(build_id), &token, RUN_MARK_HOURS.hours()).await?;
    Ok((died, RunMark { build_id, token, context: laravel::context::Context::current() }))
}

pub(super) fn died_message(number: i32, died: i64) -> String {
    let times = if died == 1 { "once".to_string() } else { format!("{died} times") };
    format!("the worker ran out of memory (or was killed) processing build #{number}, {times}")
}
