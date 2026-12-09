//! The sweep and the renders it fails or hands back: claims that ran out ([`fail_exhausted_claims`]), deleted projects'
//! renders ([`fail_deleted_projects`]), and the builds waiting on a render that changed ([`wake_waiting`]).

use super::*;

/// The error a render gets when its claims ran out: every attempt was claimed and none finished.
pub const CLAIMS_RAN_OUT: &str = "the renderer stopped before finishing this PDF, on every attempt";

/// How many renders one statement of the sweep (or a claim) changes at most.
const BATCH: i64 = 500;

/// Renders whose last claim expired with no attempts left: they'd stay `rendering` forever. They fail, and the builds
/// waiting on them are processed again (their snapshots fail with the render). Run before each claim and by [`sweep`],
/// [`BATCH`] at a time. Returns them.
///
/// # Errors
/// On a database or queue error.
pub async fn fail_exhausted_claims() -> laravel::Result<Vec<Render>> {
    let (timeout, attempts, batch) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS, BATCH);
    let failed: Vec<Render> = db::query!(
        "UPDATE renders SET state = 'failed', error = {CLAIMS_RAN_OUT}, completed_at = now(), updated_at = now(), \
           render_ms = (EXTRACT(EPOCH FROM (now() - claimed_at)) * 1000)::BIGINT, claim_token_hash = NULL \
         WHERE id IN (SELECT id FROM renders \
           WHERE state = 'rendering' AND claimed_at < now() - make_interval(secs => {timeout}) \
             AND attempts >= {attempts} \
           ORDER BY id LIMIT {batch} FOR UPDATE SKIP LOCKED) \
         RETURNING *"
    )
    .select_as()
    .await?;
    wake_all(&failed).await?;
    Ok(failed)
}

/// The error a render of a deleted project gets: nothing will look at its pages. Not counted as a renderer failure in
/// the metrics.
pub const PROJECT_DELETED: &str = "its project was deleted";

/// Fail a deleted project's renders still queued, being drawn or checked ([`PROJECT_DELETED`]), [`BATCH`] at a time,
/// and process again the builds waiting on them, each once. Run by [`sweep`]; [`claim`] skips them. Returns how many.
///
/// # Errors
/// On a database or queue error.
pub async fn fail_deleted_projects() -> laravel::Result<usize> {
    let batch = BATCH;
    let mut total = 0;
    loop {
        let deleted: Vec<Render> = db::query!(
            "UPDATE renders SET state = 'failed', error = {PROJECT_DELETED}, completed_at = now(), updated_at = now(), \
               render_ms = (EXTRACT(EPOCH FROM (now() - claimed_at)) * 1000)::BIGINT, claim_token_hash = NULL, \
               report = NULL, finishing_until = NULL \
             WHERE id IN (SELECT r.id FROM renders r JOIN projects p ON p.id = r.project_id \
               WHERE p.deleted_at IS NOT NULL AND r.state IN ('queued', 'rendering', 'verifying') \
               ORDER BY r.id LIMIT {batch} FOR UPDATE OF r SKIP LOCKED) \
             RETURNING *"
        )
        .select_as()
        .await?;
        wake_all(&deleted).await?;
        total += deleted.len();
        if deleted.len() < usize::try_from(batch).unwrap_or(usize::MAX) {
            return Ok(total);
        }
    }
}

/// What [`sweep`] did.
#[derive(Debug, Default)]
pub struct Swept {
    /// Renders whose claim expired (the renderer went away), queued again for the next renderer.
    pub requeued: usize,
    /// Renders whose claim expired with no attempts left, failed ([`CLAIMS_RAN_OUT`]).
    pub out_of_attempts: usize,
    /// Renders of a deleted project still waiting or being drawn, failed ([`PROJECT_DELETED`]).
    pub project_deleted: usize,
    /// Renders `verifying` with no check working on them ([`VERIFY_RECHECK_SECONDS`]), checked again.
    pub rechecked: usize,
    /// Renders still `verifying` [`VERIFY_GIVE_UP_SECONDS`] after their report, failed.
    pub unverified: usize,
}

/// Recover renders a renderer or a job left behind, every minute from the scheduler's builds sweep, whether or not any
/// renderer is claiming (5 Dec 2026: render 798's renderer was restarted while reporting, and the render stayed
/// `rendering`):
/// - a deleted project's renders still queued, being drawn or checked fail ([`fail_deleted_projects`]);
/// - a claim older than [`CLAIM_TIMEOUT_SECONDS`] is dropped: the render is queued again while it has attempts left
///   (its old claim's token no longer works), else it fails ([`fail_exhausted_claims`]);
/// - a render `verifying` that no check is working on has its check queued again, at most once per
///   [`VERIFY_RECHECK_SECONDS`] (`verify_checked_at`): a lost job, or one an old worker refused during a deploy;
/// - a render still `verifying` [`VERIFY_GIVE_UP_SECONDS`] after its report (`reported_at`) fails.
///
/// The builds waiting on a render that failed are processed again, each once.
///
/// # Errors
/// On a database or queue error.
pub async fn sweep() -> laravel::Result<Swept> {
    let project_deleted = fail_deleted_projects().await?;
    let mut out_of_attempts = 0;
    loop {
        let n = fail_exhausted_claims().await?.len();
        out_of_attempts += n;
        if n < usize::try_from(BATCH).unwrap_or(usize::MAX) {
            break;
        }
    }
    let (timeout, attempts) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS);
    let requeued = db::query!(
        "UPDATE renders SET state = 'queued', claim_token_hash = NULL, updated_at = now() \
         WHERE state = 'rendering' AND claimed_at < now() - make_interval(secs => {timeout}) \
           AND attempts < {attempts}"
    )
    .update()
    .await?;
    let (give_up, batch) = (VERIFY_GIVE_UP_SECONDS, BATCH);
    let stale: Vec<i64> = db::query!(
        "SELECT id FROM renders WHERE state = 'verifying' \
           AND COALESCE(reported_at, updated_at) < now() - make_interval(secs => {give_up}) \
           AND (finishing_until IS NULL OR finishing_until < now()) \
         ORDER BY id LIMIT {batch}"
    )
    .select_as()
    .await?;
    let mut unverified = Vec::new();
    for id in &stale {
        if let Some(failed) = give_up_unverified(*id).await? {
            unverified.push(failed);
        }
    }
    wake_all(&unverified).await?;
    let recheck = VERIFY_RECHECK_SECONDS;
    let lost: Vec<i64> = db::query!(
        "UPDATE renders SET verify_checked_at = now() \
         WHERE id IN (SELECT id FROM renders WHERE state = 'verifying' \
           AND (finishing_until IS NULL OR finishing_until < now()) \
           AND COALESCE(verify_checked_at, reported_at, updated_at) < now() - make_interval(secs => {recheck}) \
           ORDER BY id LIMIT {batch} FOR UPDATE SKIP LOCKED) \
         RETURNING id"
    )
    .select_as()
    .await?;
    for id in &lost {
        crate::jobs::finish_render::FinishRender { render_id: *id }.dispatch().await?;
    }
    super::forget_old_turns().await?;
    Ok(Swept {
        requeued: usize::try_from(requeued).unwrap_or(usize::MAX),
        out_of_attempts,
        project_deleted,
        rechecked: lost.len(),
        unverified: unverified.len(),
    })
}

/// Process again every build waiting on this render: the processing builds with a snapshot drawn by it, and, for a
/// render drawing a base's PDF again with a head's renderer settings (`redraw_base` in processing), the project's
/// processing builds with a document of the same name and platform as a snapshot of that file. Not every processing
/// build in the project: on 4 Dec 2026 that queued `ProcessBuild` for each of them about three times a second.
/// Processing a build that's still waiting does nothing.
///
/// # Errors
/// On a database or queue error.
pub async fn wake_waiting(render: &Render) -> laravel::Result<()> {
    wake_all(std::slice::from_ref(render)).await
}

/// [`wake_waiting`] for many renders: each build waiting on any of them is processed again once.
///
/// # Errors
/// On a database or queue error.
pub async fn wake_all(renders: &[Render]) -> laravel::Result<()> {
    let mut builds = std::collections::BTreeSet::new();
    for render in renders {
        let (render_id, project_id, blob) = (render.id, render.project_id, render.source_blob.as_str());
        let fingerprint = render.source_fingerprint.as_str();
        // A base redraw's build waits on the snapshots of that name: those holding its file, and those whose PDF was
        // never uploaded (drawn from a stored copy, [`stored_copy`]), found through their render of the same content.
        let rows = db::query!(
            "SELECT b.id FROM builds b JOIN snapshots s ON s.build_id = b.id \
             WHERE b.state = 'processing' AND s.render_id = {render_id} \
             UNION \
             SELECT b.id FROM builds b JOIN snapshots s ON s.build_id = b.id \
             WHERE b.state = 'processing' AND b.project_id = {project_id} AND s.kind = 'document' \
               AND (s.name, s.platform) IN ( \
                 SELECT o.name, o.platform FROM snapshots o WHERE o.source_blob = {blob} AND o.kind = 'document' \
                 UNION SELECT o.name, o.platform FROM snapshots o JOIN renders r ON r.id = o.render_id \
                 WHERE r.project_id = {project_id} AND r.source_fingerprint = {fingerprint} AND o.kind = 'document')"
        )
        .select()
        .await?;
        builds.extend(rows.iter().filter_map(|r| r.try_get::<i64>("id").ok()));
    }
    for build_id in builds {
        crate::jobs::process_build::ProcessBuild { build_id }.dispatch().await?;
    }
    Ok(())
}
