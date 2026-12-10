//! Retry a finished build's failed snapshots (`retry_failed`, MCP and API): a comparison that failed for a passing
//! reason (the store answering 500 through an outage, 7 Dec 2026) shouldn't need a new CI run. The failed snapshots go
//! back to pending, a failed render behind one gets fresh attempts, and the build is processed again the usual way,
//! comparing every snapshot (diffs are cached and credits charge only what's new). A snapshot that failed for a real
//! reason fails again. A failure the CI client sent (its test crashed: no file, its own message) is the test's, and
//! stays as it is.

use laravel::db;

use crate::models::{Build, Project, Snapshot};

/// How long after a retry the same build can be retried again.
pub const RETRY_COOLDOWN_SECONDS: i64 = 60;

fn cooldown_key(build_id: i64) -> String {
    format!("builds.retry:{build_id}")
}

/// What a build's "visualci.yml" item was reviewed as before a retry, kept while the run recreates the item
/// ([`super::compare::record_config_change`]): (its fingerprint, its review).
pub(super) fn config_review_key(build_id: i64) -> String {
    format!("builds.retry.config_review:{build_id}")
}

/// Whether `retry_failed` would run on `build`, and how many failed snapshots it would compare again: `Err` says why
/// not. The one place its refusals live, so get_build names retry_failed only when the call would run (sc-12161).
///
/// # Errors
/// On a database error.
pub async fn eligible(build: &Build, project: &Project) -> laravel::Result<Result<usize, String>> {
    let id = build.id;
    if build.state != "completed" {
        return Ok(Err(format!(
            "only a completed build's failed snapshots can be retried; build #{} is {}",
            build.number, build.state
        )));
    }
    if let Some(covered) = build.covered_by_build_id {
        let number = Build::find(covered).await?.map(|b| b.number).unwrap_or_default();
        return Ok(Err(format!("build #{} shows build #{number}'s result: retry build #{number}", build.number)));
    }
    if matches!(build.review_state.as_str(), "superseded" | "closed") {
        return Ok(Err(format!("build #{} is {}: a newer build replaced it", build.number, build.review_state)));
    }
    let (project_id, branch, name, mode) = (build.project_id, &build.branch, &build.name, &build.mode);
    let environment = &build.environment;
    // A newer build that compared or is comparing; one that only follows this build (a rerun of its CI jobs, which
    // shows this build's result) takes the retried result with it (`reruns::update_followers`).
    let newer: Option<i32> = db::query!(
        "SELECT MAX(number) FROM builds WHERE project_id = {project_id} AND branch = {branch} AND name = {name} \
           AND mode = {mode} AND environment = {environment} AND id > {id} \
           AND state IN ('processing', 'completed') AND covered_by_build_id IS DISTINCT FROM {id}"
    )
    .scalar()
    .await?
    .flatten();
    if let Some(newer) = newer {
        return Ok(Err(format!(
            "build #{newer} is newer on {branch}: only a branch's newest build of a suite can be retried, since a \
             retry compares with the branch's current baselines. Retry build #{newer} if it has failures"
        )));
    }
    let failed = Snapshot::query()
        .filter(Snapshot::build_id.eq(id) & Snapshot::state.eq("failed") & !Snapshot::source_blob.is_null())
        .get()
        .await?;
    if failed.is_empty() {
        return Ok(Err(format!(
            "none of build #{}'s snapshots failed in VisualCI: there's nothing to retry (a failure the test sent \
             itself is fixed by running the test again)",
            build.number
        )));
    }
    // Compared again, an approved change would match its own approval and read as unchanged.
    let approved: Option<i64> = db::query!(
        "SELECT id FROM snapshots WHERE build_id = {id} AND review = 'approved' AND platform <> 'visualci' LIMIT 1"
    )
    .scalar()
    .await?;
    if approved.is_some() {
        return Ok(Err(format!(
            "build #{} has approved changes, which a retry would compare again: run the CI job again instead",
            build.number
        )));
    }
    if laravel::cache::get::<bool>(&cooldown_key(id)).await.ok().flatten().is_some() {
        return Ok(Err(format!("build #{} was retried under a minute ago: wait for that run to finish", build.number)));
    }
    let org = crate::models::Organization::find_or_fail(project.organization_id).await?;
    if super::credits::out_of_credits_for(&org, super::credits::Spender::for_build(project, build)).await? {
        return Ok(Err(
            "the organization is out of credits: a retry compares the build again. Add credits or wait for next \
             month's allowance"
                .into(),
        ));
    }
    Ok(Ok(failed.len()))
}

/// Retry `build`'s failed snapshots: the build goes back to processing and `ProcessBuild` is queued. `Err` says why it
/// can't be retried: it isn't completed, it shows another build's result, a newer build of its suite is on its branch
/// (a re-run compares with the branch's current baselines), none of its snapshots failed, it has approved changes, it
/// was retried under a minute ago, or the organization is out of credits.
///
/// # Errors
/// On a database or queue error.
pub async fn retry_failed(build: &Build, project: &Project) -> laravel::Result<Result<Build, String>> {
    let failed = match eligible(build, project).await? {
        Ok(n) => n,
        Err(why) => return Ok(Err(why)),
    };
    let (id, project_id) = (build.id, build.project_id);
    let config_item = Snapshot::query()
        .filter(Snapshot::build_id.eq(id) & Snapshot::platform.eq(super::snapshots::CONFIG_PLATFORM))
        .first()
        .await?;
    let reopened = db::transaction(async |_| {
        super::processing::lock(id).await?;
        // Moved on meanwhile (another retry, a review closing it): nothing changes.
        let reopened: Option<i64> = db::query!(
            "UPDATE builds SET state = 'processing', finalized_at = now(), updated_at = now() \
             WHERE id = {id} AND state = 'completed' AND covered_by_build_id IS NULL \
               AND EXISTS (SELECT 1 FROM snapshots WHERE build_id = {id} AND state = 'failed' AND source_blob IS NOT NULL) \
             RETURNING id"
        )
        .scalar()
        .await?;
        if reopened.is_none() {
            return Ok(false);
        }
        // Groups read from another build when it concluded (`groups::source_unchanged` deleted their rows) are this
        // build's own rows again, unchanged as they were: the run compares only its own rows, and would take them
        // for removed. Concluding sources them again.
        db::query!(
            "INSERT INTO snapshots (pid, build_id, group_key, name, platform, kind, format, source_fingerprint, \
               source_blob, render_id, engine, threshold, ignore_anti_aliasing, meta, ignore_rules, environment, \
               state, base_snapshot_id, created_at, updated_at) \
             SELECT gen_random_uuid(), g.build_id, s.group_key, s.name, s.platform, s.kind, s.format, \
               s.source_fingerprint, s.source_blob, s.render_id, s.engine, s.threshold, s.ignore_anti_aliasing, \
               s.meta, s.ignore_rules, s.environment, 'unchanged', s.id, now(), now() \
             FROM build_groups g JOIN snapshots s ON s.build_id = g.source_build_id AND s.group_key = g.key \
             WHERE g.build_id = {id} AND g.source_build_id IS NOT NULL AND s.platform <> 'visualci' \
             ON CONFLICT (build_id, name, platform) DO NOTHING"
        )
        .insert()
        .await?;
        db::query!("UPDATE build_groups SET source_build_id = NULL WHERE build_id = {id}").update().await?;
        // A failed render is cached by fingerprint and shared: fresh attempts let this build's run queue it again
        // (`renders::find_or_queue_as`), and the snapshot finds its render anew.
        db::query!(
            "UPDATE renders SET attempts = 0, error = NULL, updated_at = now() WHERE state = 'failed' \
               AND id IN (SELECT render_id FROM snapshots WHERE build_id = {id} AND state = 'failed' \
                 AND source_blob IS NOT NULL)"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE snapshots SET state = 'pending', error = NULL, review = NULL, render_id = NULL, updated_at = now() \
             WHERE build_id = {id} AND state = 'failed' AND source_blob IS NOT NULL"
        )
        .update()
        .await?;
        Ok(true)
    })
    .await?;
    if !reopened {
        return Ok(Err(format!("build #{} changed meanwhile: look at it again", build.number)));
    }
    use laravel::time::ToSpan;
    laravel::cache::put(&cooldown_key(id), true, RETRY_COOLDOWN_SECONDS.seconds()).await?;
    if let Some(item) = config_item.filter(|s| s.review.is_some()) {
        let kept = (item.source_fingerprint, item.review.unwrap_or_default());
        laravel::cache::put(&config_review_key(id), kept, 1.days()).await?;
    }
    tracing::info!(build = id, failed, "retrying a build's failed snapshots");
    // The page shows it processing; the check and pull request comment change when the run concludes.
    crate::live::tell(project_id, Some(id)).await;
    crate::jobs::process_build::ProcessBuild { build_id: id }.dispatch().await?;
    Ok(Ok(Build::find_or_fail(id).await?))
}
