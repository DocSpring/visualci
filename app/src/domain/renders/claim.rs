//! Handing renders to renderers in turns (9 Dec 2026: a replay of 3 builds × 827 snapshots queued 400 renders, and two
//! renderers clear about 1,000 an hour). Organizations take turns, then their projects, then their builds: each claim
//! goes to the organization served longest ago (never served first), within it to the project served longest ago,
//! within that to the build served longest ago, and to that build's oldest render. `render_turns` records when each
//! was last served. So one account's flood of PDFs can't hold the renderers from everyone else, an organization of
//! many projects gets no more turns than one of one, and a one-page build behind big builds is drawn next.
//!
//! A build waits on a render through its snapshots (`snapshots.render_id`), a group it takes from another build's
//! (`build_groups.source_build_id`), or made it (`made_by_build_id`): a render several builds need takes the turn of
//! whichever of them is due first, and serves them all.

use laravel::db;

use super::{CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS, fail_exhausted_claims};
use crate::models::Render;

/// How long a turn is remembered: an organization, project or build not served for this long has its row dropped
/// ([`forget_old_turns`]), and counts as never served.
const REMEMBERED_HOURS: i64 = 24;

/// Hand the next waiting render for `renderer_version` to a renderer, in turns (above), with the token its claim gets
/// (the renderer needs it to upload the render's pages and complete it), or `None` when there's nothing to do. A claim
/// older than [`CLAIM_TIMEOUT_SECONDS`] is handed out again, until [`MAX_ATTEMPTS`]; past that the render fails
/// ([`fail_exhausted_claims`]). A deleted project's render is never handed out (the sweep fails it,
/// [`super::fail_deleted_projects`]). The version must match the render's exactly (the last part of
/// `engine/dpi/version`), a render keyed `+text` goes only to a renderer that reads layouts (`text_layout`), and an
/// Office document's (its blob's content type, [`visualci_core::office`]) only to one that converts them (`office`).
/// An older renderer that picks an Office render takes nothing and asks again: that lasts only while a deploy rolls
/// out, until the renderers that convert are up.
///
/// One claim at a time ([`CLAIM_LOCK`], held to the end of its transaction): picking the render, taking it and
/// recording the turn commit together, so renderers asking at once are served in turn (the second sees the first's
/// turn), and a claim that fails anywhere leaves the render as it was, its attempt unspent. A claim takes about 10 ms;
/// one that waits on a lock longer than [`CLAIM_LOCK_TIMEOUT`] fails, and the renderer asks again.
///
/// # Errors
/// On a database error.
pub async fn claim(
    renderer_version: &str,
    text_layout: bool,
    office: bool,
) -> laravel::Result<Option<(Render, String)>> {
    let started = std::time::Instant::now();
    let claimed = claim_timed(renderer_version, text_layout, office).await?;
    // The organization served, for the metrics' count of turns (a render of a purged project has none)
    let organization = match claimed.as_ref().and_then(|(r, _)| r.project_id) {
        Some(project) => db::query!("SELECT organization_id FROM projects WHERE id = {project}").scalar().await?,
        None => None,
    };
    super::claim_metrics::record(started.elapsed().as_secs_f64(), organization);
    Ok(claimed)
}

async fn claim_timed(
    renderer_version: &str,
    text_layout: bool,
    office: bool,
) -> laravel::Result<Option<(Render, String)>> {
    fail_exhausted_claims().await?;
    let token = laravel::str::random(40);
    let hash = visualci_core::sha256_hex(token.as_bytes());
    let render = db::transaction(async |tx| {
        let (lock, wait) = (CLAIM_LOCK, CLAIM_LOCK_TIMEOUT);
        db::query!(tx, "SELECT set_config('lock_timeout', {wait}, true)").update().await?;
        db::query!(tx, "SELECT pg_advisory_xact_lock({lock})").update().await?;
        // Taken by anything but a claim (a build dropping it) since it was picked: pick again.
        for _ in 0..3 {
            let Some(id) = next(tx, renderer_version, text_layout).await? else {
                // No project's turn: only a render whose project was purged (none to take turns) may wait.
                return take(tx, None, (renderer_version, text_layout, office), &hash).await;
            };
            if let Some(render) = take(tx, Some(id), (renderer_version, text_layout, office), &hash).await? {
                served(tx, render.id).await?;
                return Ok(Some(render));
            }
        }
        Ok(None)
    })
    .await?;
    Ok(render.map(|r| (r, token)))
}

/// The advisory lock every claim holds to the end of its transaction ([`claim`]).
const CLAIM_LOCK: i64 = 0x7669_7375_616c_6369; // "visualci"

/// How long a claim waits on a lock (the claim lock, a render's row, a turn) before it fails.
const CLAIM_LOCK_TIMEOUT: &str = "5s";

/// The render whose turn it is: of the projects with claimable renders, the organization served longest ago, then its
/// project, then of that project's builds waiting (`receiving` or `processing`) the one served longest ago, and that
/// build's oldest render (one it made, else one it shares through a snapshot or a group). The project's oldest render
/// is a candidate too, under the build that made it, so a render no waiting build claims still gets its turn. `None`
/// when none waits. Each project and build is found one index entry at a time (`renders_waiting_by_project`,
/// `renders_waiting_by_build`), never by reading every waiting render: 4 ms with 40,000 waiting in one project, or
/// across 50 organizations.
async fn next(
    tx: &mut db::AnyTransaction<'_>,
    renderer_version: &str,
    text_layout: bool,
) -> laravel::Result<Option<i64>> {
    let (timeout, attempts) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS);
    let id: Option<Option<i64>> = db::query!(
        tx,
        "WITH RECURSIVE projects_waiting AS ( \
           SELECT MIN(project_id) AS id FROM renders WHERE state IN ('queued', 'rendering') \
           UNION ALL \
           SELECT (SELECT MIN(r.project_id) FROM renders r \
             WHERE r.state IN ('queued', 'rendering') AND r.project_id > pw.id) \
           FROM projects_waiting pw WHERE pw.id IS NOT NULL), \
         waiting AS MATERIALIZED ( \
           SELECT pw.id AS project_id, p.organization_id AS org, f.first \
           FROM projects_waiting pw JOIN projects p ON p.id = pw.id AND p.deleted_at IS NULL, \
           LATERAL (SELECT r.id AS first FROM renders r \
             WHERE r.project_id = pw.id AND r.state IN ('queued', 'rendering') \
               AND (r.state = 'queued' OR r.claimed_at < now() - make_interval(secs => {timeout})) \
               AND substring(r.renderer from '^[^/]*/[^/]*/(.*)$') = {renderer_version} \
               AND r.attempts < {attempts} AND ({text_layout} OR r.renderer NOT LIKE '%+text/%') \
             ORDER BY r.project_id, r.id LIMIT 1) f), \
         org AS (SELECT w.org FROM waiting w \
           LEFT JOIN render_turns t ON t.kind = 'organization' AND t.id = w.org \
           GROUP BY w.org, t.served_at ORDER BY t.served_at NULLS FIRST, MIN(w.first) LIMIT 1), \
         project AS (SELECT w.project_id FROM waiting w JOIN org USING (org) \
           LEFT JOIN render_turns t ON t.kind = 'project' AND t.id = w.project_id \
           ORDER BY t.served_at NULLS FIRST, w.first LIMIT 1), \
         candidates AS ( \
           SELECT COALESCE(r.made_by_build_id, 0) AS build_id, r.id FROM project JOIN waiting w USING (project_id) \
             JOIN renders r ON r.id = w.first \
           UNION ALL \
           SELECT b.id, f.id FROM builds b JOIN project USING (project_id), LATERAL ( \
             (SELECT r.id FROM renders r WHERE r.made_by_build_id = b.id AND r.state IN ('queued', 'rendering') \
               AND (r.state = 'queued' OR r.claimed_at < now() - make_interval(secs => {timeout})) \
               AND substring(r.renderer from '^[^/]*/[^/]*/(.*)$') = {renderer_version} \
               AND r.attempts < {attempts} AND ({text_layout} OR r.renderer NOT LIKE '%+text/%') \
               ORDER BY r.id LIMIT 1) \
             UNION ALL \
             (SELECT r.id FROM (SELECT s.render_id FROM snapshots s WHERE s.build_id = b.id AND s.render_id IS NOT NULL \
               UNION ALL SELECT s.render_id FROM build_groups g JOIN snapshots s \
                 ON s.build_id = g.source_build_id AND s.group_key = g.key \
               WHERE g.build_id = b.id AND s.render_id IS NOT NULL OFFSET 0) s, \
               LATERAL (SELECT r.id FROM renders r WHERE r.id = s.render_id AND r.state IN ('queued', 'rendering') \
               AND (r.state = 'queued' OR r.claimed_at < now() - make_interval(secs => {timeout})) \
               AND substring(r.renderer from '^[^/]*/[^/]*/(.*)$') = {renderer_version} \
               AND r.attempts < {attempts} AND ({text_layout} OR r.renderer NOT LIKE '%+text/%') LIMIT 1) r LIMIT 1) \
             LIMIT 1) f \
           WHERE b.state IN ('receiving', 'processing')), \
         build AS (SELECT c.id FROM candidates c \
           LEFT JOIN render_turns t ON t.kind = 'build' AND t.id = c.build_id \
           ORDER BY t.served_at NULLS FIRST, c.id LIMIT 1) \
         SELECT id FROM build"
    )
    .scalar()
    .await?;
    Ok(id.flatten())
}

/// Claim render `id` if it's still claimable and no one else holds it, or with `None` the oldest claimable render.
/// `renderer`: its version, and whether it reads layouts and converts Office documents ([`claim`]).
async fn take(
    tx: &mut db::AnyTransaction<'_>,
    id: Option<i64>,
    renderer: (&str, bool, bool),
    hash: &str,
) -> laravel::Result<Option<Render>> {
    let (renderer_version, text_layout, office) = renderer;
    let (timeout, attempts) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS);
    db::query!(
        tx,
        "UPDATE renders SET state = 'rendering', claimed_at = now(), attempts = attempts + 1, updated_at = now(), \
           claim_token_hash = {hash}, \
           wait_ms = COALESCE(wait_ms, (EXTRACT(EPOCH FROM (now() - created_at)) * 1000)::BIGINT) \
         WHERE id = (SELECT r.id FROM renders r WHERE ({id}::BIGINT IS NULL OR r.id = {id}) \
             AND substring(r.renderer from '^[^/]*/[^/]*/(.*)$') = {renderer_version} \
             AND (r.state = 'queued' OR (r.state = 'rendering' AND r.claimed_at < now() - make_interval(secs => {timeout}))) \
             AND r.attempts < {attempts} AND ({text_layout} OR r.renderer NOT LIKE '%+text/%') \
             AND ({office} OR NOT EXISTS (SELECT 1 FROM blobs b WHERE b.sha256 = r.source_blob \
               AND (b.content_type LIKE 'application/vnd.openxmlformats-officedocument.%' \
                 OR b.content_type LIKE 'application/vnd.oasis.opendocument.%'))) \
             AND NOT EXISTS (SELECT 1 FROM projects p WHERE p.id = r.project_id AND p.deleted_at IS NOT NULL) \
           ORDER BY r.id LIMIT 1 FOR UPDATE SKIP LOCKED) \
         RETURNING *"
    )
    .select_one_as()
    .await
}

/// Record that render `id`'s organization, project and every build waiting on it were served now, in key order.
async fn served(tx: &mut db::AnyTransaction<'_>, id: i64) -> laravel::Result<()> {
    db::query!(
        tx,
        "INSERT INTO render_turns (kind, id, served_at) \
         SELECT kind, key, clock_timestamp() FROM (SELECT DISTINCT kind, key FROM renders r, LATERAL ( \
           SELECT 'organization' AS kind, \
             COALESCE((SELECT p.organization_id FROM projects p WHERE p.id = r.project_id), 0) AS key \
           UNION ALL SELECT 'project', r.project_id \
           UNION ALL SELECT 'build', COALESCE(r.made_by_build_id, 0) \
           UNION ALL SELECT 'build', s.build_id FROM snapshots s WHERE s.render_id = r.id \
           UNION ALL SELECT 'build', g.build_id FROM snapshots s \
             JOIN build_groups g ON g.source_build_id = s.build_id AND g.key = s.group_key WHERE s.render_id = r.id) k \
         WHERE r.id = {id} AND key IS NOT NULL) served ORDER BY kind, key \
         ON CONFLICT (kind, id) DO UPDATE SET served_at = EXCLUDED.served_at"
    )
    .insert()
    .await?;
    Ok(())
}

/// Drop the turns not served for [`REMEMBERED_HOURS`]: the sweep's.
///
/// # Errors
/// On a database error.
pub async fn forget_old_turns() -> laravel::Result<u64> {
    let hours = REMEMBERED_HOURS;
    db::query!("DELETE FROM render_turns WHERE served_at < now() - make_interval(hours => {hours}::INT)").delete().await
}
