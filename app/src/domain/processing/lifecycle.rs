//! How a build ends when nobody finalizes it: timeouts, aborts, runs that ended, idle local builds, and the sweep that
//! restarts or stops builds stuck in processing.

use super::lock::processing_lock;
use super::*;
use crate::domain::ci_jobs::CiJob;

/// How long a local build may wait for its next upload before it's finished as a subset ([`LOCAL_FINISHED`]). CI
/// builds wait their project's `receive_timeout_minutes` instead ([`expire_abandoned`]).
pub const LOCAL_FINISH_AFTER_MINUTES: i32 = 60;

/// `error_code` of a CI build that timed out: nothing arrived for its project's `receive_timeout_minutes`, so it was
/// closed ([`timed_out_error`]). Its check completes as `timed_out`, and people and agents see "Timed out".
pub const TIMED_OUT: &str = "timed_out";

/// The error a timed-out build carries, with its project's timeout. Its first clause, up to ", so ", is the check's
/// title: "Timed out: no uploads for 60 minutes".
#[must_use]
pub fn timed_out_error(minutes: i32) -> String {
    format!(
        "Timed out: no uploads for {minutes} minutes, so VisualCI closed this build: the CI job most likely stopped \
         before `visualci build finalize`. Re-run the job to send a new build."
    )
}

/// `error_code` of a build its CI job closed itself, saying it failed (`POST /api/v1/builds/{id}/abort`, [`abort`]).
pub const ABORTED: &str = "aborted";

/// The longest message an aborted build keeps from its CI job, in characters.
pub const ABORT_MESSAGE_MAX: usize = 1000;

/// The error an aborted build carries: the CI job's message, trimmed and cut to [`ABORT_MESSAGE_MAX`] characters, or
/// a general one without it.
#[must_use]
pub fn aborted_error(message: Option<&str>) -> String {
    let message = message.map(str::trim).filter(|m| !m.is_empty());
    let why = message.map_or_else(
        || "the CI job stopped before `visualci build finalize`".to_string(),
        |m| m.chars().take(ABORT_MESSAGE_MAX).collect(),
    );
    format!("The CI job sending this build failed, so VisualCI closed it: {why}")
}

/// Close a build its CI job gave up on (an upload refused, a crash before `visualci build finalize`): one still
/// receiving fails at once with [`ABORTED`] and [`aborted_error`], and its check and pages follow (`BuildChanged`),
/// as [`expire_abandoned`]'s do. Its queued renders stay, as theirs do: a later empty rerun may finalize the build
/// and compare it (`reruns::unfinished`). A build already processing, completed or failed is left as it is, so the
/// CLI may call this more than once. `by`, the CI job closing it, is recorded: another attempt of that job may reopen
/// it (`reruns::reopen`). Returns the build as it is now.
///
/// # Errors
/// On a database or queue error.
pub async fn abort(build_id: i64, message: Option<&str>, by: Option<&CiJob>) -> laravel::Result<Build> {
    let error = aborted_error(message);
    let (job, attempt) = (by.map(|j| j.job.as_str()), by.map(|j| j.attempt.as_str()));
    let closed: Option<i64> = db::query!(
        "UPDATE builds SET state = 'failed', conclusion = 'failed', review_state = 'none', error = {error}, \
           error_code = {ABORTED}, completed_at = now(), updated_at = now(), \
           aborted_by_job = {job}, aborted_by_attempt = {attempt} \
         WHERE id = {build_id} AND state = 'receiving' RETURNING id"
    )
    .scalar()
    .await?;
    if closed.is_some() {
        crate::events::BuildChanged { build_id }.dispatch().await?;
    }
    Build::find_or_fail(build_id).await
}

/// `error_code` of a build VisualCI's staff stopped ([`stop`]): one that kept killing workers, say.
pub const STOPPED: &str = "stopped";

/// The error a build staff stopped carries: their `message` for the customer, if any, and what to do.
#[must_use]
pub fn stopped_error(message: Option<&str>) -> String {
    let why = message.map(str::trim).filter(|m| !m.is_empty()).map(|m| format!(": {m}")).unwrap_or_default();
    format!("VisualCI's team stopped this build{why}. Re-run the CI job to send it again.")
}

/// Stop a build that's receiving or processing, for VisualCI's staff (the admin `abort_build`): it fails with
/// [`STOPPED`] and [`stopped_error`], and its check and pages follow (`BuildChanged`). Taken under the build's
/// processing lock, so a run working on it finishes first; a run whose worker died holds it until the lock lapses
/// ([`super::HOLD_SECONDS`]). Its count of runs that died starts again. `Err` says why it can't be stopped: it already
/// ended, or a run held it past [`super::JOB_WAIT_SECONDS`].
///
/// # Errors
/// On a database or cache error.
pub async fn stop(build_id: i64, message: Option<&str>) -> laravel::Result<Result<Build, String>> {
    let error = stopped_error(message);
    let out = exclusive(build_id, JOB_WAIT_SECONDS, || async move {
        let build = Build::find_or_fail(build_id).await?;
        if !matches!(build.state.as_str(), "receiving" | "processing") {
            return Ok(Err(format!(
                "build {} is {}: only a receiving or processing build can be stopped",
                build.number, build.state
            )));
        }
        laravel::cache::forget(&running_key(build_id)).await?;
        laravel::cache::forget(&died_key(build_id)).await?;
        fail_with(build, STOPPED, error).await?;
        Ok(Ok(()))
    })
    .await;
    match out {
        Err(e) if e.is::<laravel::cache::LockTimeout>() => {
            Ok(Err("a run is processing the build: try again once it ends, or once its worker's lock lapses".into()))
        }
        Err(e) => Err(e),
        Ok(Err(why)) => Ok(Err(why)),
        Ok(Ok(())) => {
            Box::pin(crate::events::BuildChanged { build_id }.dispatch().into_future()).await?;
            Ok(Ok(Build::find_or_fail(build_id).await?))
        }
    }
}

/// A receiving build's CI job is still working on it (`POST /api/v1/builds/{id}/alive`): its timeout counts from now.
/// A build in any other state is left as it is. Returns the build as it is now.
///
/// # Errors
/// On a database error.
pub async fn keep_alive(build_id: i64) -> laravel::Result<Build> {
    db::query!("UPDATE builds SET updated_at = now() WHERE id = {build_id} AND state = 'receiving'").update().await?;
    Build::find_or_fail(build_id).await
}

/// Builds nothing arrived for in their time (in one project, or everywhere): CI builds time out after their project's
/// `receive_timeout_minutes`, failing with [`TIMED_OUT`] and [`timed_out_error`]; local runs (which often end without
/// finalizing) are finished as subsets after [`LOCAL_FINISH_AFTER_MINUTES`] and processed. Their checks and pages
/// follow (`BuildChanged`). Returns how many it expired.
///
/// # Errors
/// On a database or queue error.
pub async fn expire_abandoned(project_id: Option<i64>) -> laravel::Result<usize> {
    let ids =
        |rows: Vec<laravel::db::AnyRow>| -> Vec<i64> { rows.iter().filter_map(|r| r.try_get("id").ok()).collect() };
    // CI builds quiet for longer than their project's timeout. A build's last arrival counts its bundles too: a big
    // bundle can take minutes to send.
    let quiet = db::query!(
        "SELECT b.id, p.receive_timeout_minutes AS minutes FROM builds b JOIN projects p ON p.id = b.project_id \
         WHERE b.mode <> 'local' AND b.state = 'receiving' \
           AND ({project_id}::BIGINT IS NULL OR b.project_id = {project_id}) \
           AND GREATEST(b.updated_at, \
             COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at), \
             COALESCE((SELECT MAX(u.updated_at) FROM bundle_uploads u WHERE u.build_id = b.id), b.created_at)) \
             < now() - make_interval(mins => p.receive_timeout_minutes) \
         ORDER BY b.id"
    )
    .select()
    .await?;
    let mut failed = Vec::new();
    for row in &quiet {
        let (id, minutes): (i64, i32) = (row.try_get("id")?, row.try_get("minutes")?);
        let error = timed_out_error(minutes);
        // Still receiving and still quiet: an upload or a finalize that came meanwhile keeps it.
        let closed: Option<i64> = db::query!(
            "UPDATE builds b SET state = 'failed', conclusion = 'failed', review_state = 'none', error = {error}, \
               error_code = {TIMED_OUT}, completed_at = now(), updated_at = now() \
             WHERE b.id = {id} AND b.state = 'receiving' \
               AND GREATEST(b.updated_at, \
                 COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at), \
                 COALESCE((SELECT MAX(u.updated_at) FROM bundle_uploads u WHERE u.build_id = b.id), b.created_at)) \
                 < now() - make_interval(mins => {minutes}) \
             RETURNING b.id"
        )
        .scalar()
        .await?;
        failed.extend(closed);
    }
    let minutes = LOCAL_FINISH_AFTER_MINUTES;
    let finished = ids(db::query!(
        "UPDATE builds b SET state = 'processing', subset = true, allow_empty = true, \
           warnings = b.warnings || jsonb_build_array({LOCAL_FINISHED}::TEXT), finalized_at = now(), updated_at = now() \
         WHERE b.mode = 'local' AND b.state = 'receiving' AND ({project_id}::BIGINT IS NULL OR b.project_id = {project_id}) \
           AND GREATEST(b.updated_at, \
             COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at)) \
             < now() - make_interval(mins => {minutes}) \
         RETURNING b.id"
    )
    .select()
    .await?);
    for id in &failed {
        crate::events::BuildChanged { build_id: *id }.dispatch().await?;
    }
    for id in &finished {
        let build = stop_if_out_of_credits(Build::find_or_fail(*id).await?).await?;
        if build.state == "processing" {
            crate::jobs::process_build::ProcessBuild { build_id: *id }.dispatch().await?;
        } else {
            crate::events::BuildChanged { build_id: *id }.dispatch().await?;
        }
    }
    Ok(failed.len() + finished.len())
}

/// The error a build carries when the GitHub Actions run sending it ended without finalizing it. Its first clause,
/// up to ", so ", is the check's title.
#[must_use]
pub fn run_ended_error(conclusion: &str, run_url: &str) -> String {
    let how = match conclusion {
        "cancelled" => "was cancelled",
        "timed_out" => "timed out",
        _ => "failed",
    };
    format!(
        "The CI run sending this build {how}, so VisualCI closed it before `visualci build finalize`: {run_url}. \
         Re-run the job to send a new build."
    )
}

/// Close the builds a GitHub Actions run was still sending when it ended without succeeding: CI builds of these
/// projects for `head_sha` that are still receiving and whose job link is that run (another workflow failing on the
/// same commit leaves them alone). They fail with [`run_ended_error`], as the sweep's abandoned builds do, and their
/// checks and pages follow. Returns how many it closed; safe to run twice.
///
/// # Errors
/// On a database or queue error.
pub async fn close_for_ended_run(
    project_ids: &[i64],
    head_sha: &str,
    run_url: &str,
    conclusion: &str,
) -> laravel::Result<usize> {
    let error = run_ended_error(conclusion, run_url);
    let (sha, url) = (head_sha.to_string(), run_url.trim_end_matches('/').to_lowercase());
    let mut ids = Vec::new();
    for &project_id in project_ids {
        let rows = db::query!(
            "UPDATE builds b SET state = 'failed', conclusion = 'failed', review_state = 'none', error = {error}, \
               completed_at = now(), updated_at = now() \
             WHERE b.project_id = {project_id} AND b.commit_sha = {sha} AND b.mode <> 'local' \
               AND b.state = 'receiving' AND rtrim(lower(b.environment_info->>'job_url'), '/') = {url} \
             RETURNING b.id"
        )
        .select()
        .await?;
        ids.extend(rows.iter().filter_map(|r| r.try_get::<i64>("id").ok()));
    }
    for id in &ids {
        crate::events::BuildChanged { build_id: *id }.dispatch().await?;
    }
    Ok(ids.len())
}

/// The warning on a local build nobody reviewed for [`LOCAL_IDLE_DAYS`].
pub const LOCAL_IDLE: &str = "Closed without review: a local build, idle for 7 days.";
/// How long a local build waits for its own person's review before it leaves the waiting lists.
pub const LOCAL_IDLE_DAYS: i32 = 7;
/// A build still processing this long after its last change, with no run holding it, is run again: its job's dispatch
/// was lost, or its run's worker was killed (a deploy) and the job's next attempt found the dead run's hold still there
/// and left it a note it never read (4 Dec 2026, build 1069). A live run renews its hold, so it's never run twice.
pub const RESTART_AFTER_MINUTES: i32 = 3;
/// A build still processing this long after it was finalized fails: something keeps it from finishing.
pub const GIVE_UP_AFTER_HOURS: i32 = 6;
/// The error on a build that never finished processing.
pub const STUCK: &str = "This build didn't finish comparing within 6 hours, so VisualCI stopped it. Re-run the CI job \
to send it again; if it happens again, tell us with `support_send`.";

/// What a sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub expired: usize,
    pub idle_local_closed: usize,
    pub restarted: usize,
    pub stuck_failed: usize,
}

/// The sweep the scheduler runs every few minutes: expire abandoned builds ([`expire_abandoned`]), close local builds
/// idle for a week, run again builds processing with no change for [`RESTART_AFTER_MINUTES`] (a lost dispatch, a
/// crashed worker), and fail builds still processing [`GIVE_UP_AFTER_HOURS`] after they were finalized.
///
/// # Errors
/// On a database or queue error.
pub async fn sweep() -> laravel::Result<Swept> {
    let expired = expire_abandoned(None).await?;
    let days = LOCAL_IDLE_DAYS;
    let idle: Vec<i64> = db::query!(
        "UPDATE builds b SET review_state = 'closed', warnings = b.warnings || jsonb_build_array({LOCAL_IDLE}::TEXT), \
           updated_at = now() \
         WHERE b.mode = 'local' AND b.review_state = 'pending' \
           AND GREATEST(b.updated_at, \
             COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at)) \
             < now() - make_interval(days => {days}) \
         RETURNING b.id"
    )
    .select_as()
    .await?;
    let hours = GIVE_UP_AFTER_HOURS;
    let stuck: Vec<i64> = db::query!(
        "UPDATE builds SET state = 'failed', conclusion = 'failed', review_state = 'none', error = {STUCK}, \
           completed_at = now(), updated_at = now() \
         WHERE state = 'processing' AND COALESCE(finalized_at, created_at) < now() - make_interval(hours => {hours}) \
         RETURNING id"
    )
    .select_as()
    .await?;
    let minutes = RESTART_AFTER_MINUTES;
    let restart: Vec<i64> = db::query!(
        "SELECT id FROM builds WHERE state = 'processing' AND updated_at < now() - make_interval(mins => {minutes}) \
         ORDER BY id"
    )
    .select_as()
    .await?;
    for id in idle.iter().chain(&stuck) {
        crate::events::BuildChanged { build_id: *id }.dispatch().await?;
    }
    let mut restarted = 0;
    for id in restart {
        if processing_lock(id)?.is_locked().await? {
            continue;
        }
        crate::jobs::process_build::ProcessBuild { build_id: id }.dispatch().await?;
        restarted += 1;
    }
    Ok(Swept { expired, idle_local_closed: idle.len(), restarted, stuck_failed: stuck.len() })
}
