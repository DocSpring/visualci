//! A rerun that joins its first run's build through the build's nonce (sc-12987). A CI that keys a suite's nonce on
//! the pipeline, not the workflow (DocSpring's CircleCI `rerun from failed`), or on a GitHub Actions run, not its
//! attempt, sends the rerun's snapshots to the build the first run made. When that run stopped before finalizing it,
//! the build may already have failed: it timed out ([`processing::TIMED_OUT`]), or its GitHub Actions run ended
//! ([`processing::run_ended_error`]). `build create` with its nonce then reopens it ([`reopen`]), so the rerun's
//! uploads arrive and its finalize compares the build, the first run's snapshots included.
//!
//! A build its CI job closed itself ([`processing::ABORTED`]) is reopened only by another attempt of that job, as the
//! request's header names it ([`CiJob`]): another job of the same run creating it mustn't undo the close.

use laravel::db;

use super::run_ended_pattern;
use crate::domain::ci_jobs::CiJob;
use crate::domain::processing;
use crate::models::Build;

/// How the warning on a build a rerun reopened starts ([`reopened_warning`]): processing keeps it.
pub const REOPENED_PREFIX: &str = "Reopened for a rerun after ";

/// The warning on a build a rerun reopened, from the error it had: one line, which customers see.
#[must_use]
pub fn reopened_warning(error_code: Option<&str>) -> String {
    let why = match error_code {
        Some(processing::TIMED_OUT) => "this build timed out",
        Some(processing::ABORTED) => "its CI job closed it",
        _ => "its CI run ended",
    };
    format!("{REOPENED_PREFIX}{why}.")
}

/// Reopen a CI build that failed before it was ever finalized, for a `build create` that names its nonce again: one
/// that timed out, one whose GitHub Actions run ended, or one its CI job closed when `by` is another attempt of that
/// job. It's `receiving` again, its timeout counts from now, and its error, conclusion and review state are
/// processing's to set again. Its check and pages follow (`BuildChanged`). Any other build is returned as it is.
///
/// # Errors
/// On a database or queue error.
pub async fn reopen(build: Build, by: Option<&CiJob>) -> laravel::Result<Build> {
    if build.state != "failed" || build.mode == "local" || build.finalized_at.is_some() {
        return Ok(build);
    }
    // The same error as when it was read: the warning names it
    let code = build.error_code.clone();
    let (id, timed_out, run_ended, warning) =
        (build.id, processing::TIMED_OUT, run_ended_pattern(), reopened_warning(build.error_code.as_deref()));
    let (aborted, job, attempt) = (processing::ABORTED, by.map(|j| j.job.as_str()), by.map(|j| j.attempt.as_str()));
    // Only while it's still as it was: two shards of a rerun creating it at once reopen it once.
    let reopened: Option<i64> = db::query!(
        "UPDATE builds SET state = 'receiving', error = NULL, error_code = NULL, conclusion = NULL, \
           review_state = 'none', completed_at = NULL, updated_at = now(), aborted_by_job = NULL, \
           aborted_by_attempt = NULL, \
           warnings = CASE WHEN warnings @> jsonb_build_array({warning}::TEXT) THEN warnings \
             ELSE warnings || jsonb_build_array({warning}::TEXT) END \
         WHERE id = {id} AND state = 'failed' AND mode <> 'local' AND finalized_at IS NULL \
           AND covered_by_build_id IS NULL AND error_code IS NOT DISTINCT FROM {code} \
           AND (error_code = {timed_out} OR (error_code IS NULL AND error LIKE {run_ended}) \
             OR (error_code = {aborted} AND aborted_by_job = {job} \
               AND aborted_by_attempt IS DISTINCT FROM {attempt})) \
         RETURNING id"
    )
    .scalar()
    .await?;
    if reopened.is_none() {
        return Ok(build);
    }
    tracing::info!(
        build_id = id,
        from = build.error_code.as_deref().unwrap_or("run ended"),
        "a rerun reopened its build"
    );
    crate::events::BuildChanged { build_id: id }.dispatch().await?;
    Build::find_or_fail(id).await
}
