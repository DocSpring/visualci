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
/// `engine/dpi/version`), and a render keyed `+text` goes only to a renderer that reads layouts (`text_layout`).
///
/// Two renderers asking at once may pick the same render: the one that finds it taken asks again, and if that's taken
/// too, takes the oldest render waiting.
///
/// # Errors
/// On a database error.
pub async fn claim(renderer_version: &str, text_layout: bool) -> laravel::Result<Option<(Render, String)>> {
    fail_exhausted_claims().await?;
    let token = laravel::str::random(40);
    let hash = visualci_core::sha256_hex(token.as_bytes());
    let mut render = None;
    for _ in 0..2 {
        // None: no project's turn, though a render of a purged project (no project) may still wait.
        let Some(id) = next(renderer_version, text_layout).await? else { break };
        render = take(Some(id), renderer_version, text_layout, &hash).await?;
        if render.is_some() {
            break;
        }
    }
    if render.is_none() {
        render = take(None, renderer_version, text_layout, &hash).await?;
    }
    let Some(render) = render else { return Ok(None) };
    served(render.id).await?;
    Ok(Some((render, token)))
}

/// The render whose turn it is: of the projects with claimable renders, the organization served longest ago, then its
/// project, then the build waiting on one of that project's renders served longest ago, and that build's oldest.
/// `None` when none waits. The projects waiting are found one index entry each (`renders_waiting_by_project`), not by
/// reading every waiting render: 5 ms with 40,000 waiting across 50 organizations.
async fn next(renderer_version: &str, text_layout: bool) -> laravel::Result<Option<i64>> {
    let (timeout, attempts) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS);
    let id: Option<Option<i64>> = db::query!(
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
             ORDER BY r.id LIMIT 1) f), \
         org AS (SELECT w.org FROM waiting w \
           LEFT JOIN render_turns t ON t.kind = 'organization' AND t.id = w.org \
           GROUP BY w.org, t.served_at ORDER BY t.served_at NULLS FIRST, MIN(w.first) LIMIT 1), \
         project AS (SELECT w.project_id FROM waiting w JOIN org USING (org) \
           LEFT JOIN render_turns t ON t.kind = 'project' AND t.id = w.project_id \
           ORDER BY t.served_at NULLS FIRST, w.first LIMIT 1), \
         claimable AS (SELECT r.id, r.made_by_build_id FROM renders r JOIN project USING (project_id) \
           WHERE r.state IN ('queued', 'rendering') \
             AND (r.state = 'queued' OR r.claimed_at < now() - make_interval(secs => {timeout})) \
             AND substring(r.renderer from '^[^/]*/[^/]*/(.*)$') = {renderer_version} \
             AND r.attempts < {attempts} AND ({text_layout} OR r.renderer NOT LIKE '%+text/%')), \
         waits AS (SELECT c.id, w.build_id FROM claimable c, LATERAL ( \
           SELECT COALESCE(c.made_by_build_id, 0) AS build_id \
           UNION SELECT s.build_id FROM snapshots s WHERE s.render_id = c.id \
           UNION SELECT g.build_id FROM snapshots s \
             JOIN build_groups g ON g.source_build_id = s.build_id AND g.key = s.group_key WHERE s.render_id = c.id) w), \
         build AS (SELECT w.build_id FROM waits w \
           LEFT JOIN render_turns t ON t.kind = 'build' AND t.id = w.build_id \
           GROUP BY w.build_id, t.served_at ORDER BY t.served_at NULLS FIRST, MIN(w.id) LIMIT 1) \
         SELECT MIN(w.id) AS id FROM waits w JOIN build USING (build_id)"
    )
    .scalar()
    .await?;
    Ok(id.flatten())
}

/// Claim render `id` if it's still claimable and no one else holds it, or with `None` the oldest claimable render.
async fn take(
    id: Option<i64>,
    renderer_version: &str,
    text_layout: bool,
    hash: &str,
) -> laravel::Result<Option<Render>> {
    let (timeout, attempts) = (CLAIM_TIMEOUT_SECONDS, MAX_ATTEMPTS);
    db::query!(
        "UPDATE renders SET state = 'rendering', claimed_at = now(), attempts = attempts + 1, updated_at = now(), \
           claim_token_hash = {hash}, \
           wait_ms = COALESCE(wait_ms, (EXTRACT(EPOCH FROM (now() - created_at)) * 1000)::BIGINT) \
         WHERE id = (SELECT r.id FROM renders r WHERE ({id}::BIGINT IS NULL OR r.id = {id}) \
             AND substring(r.renderer from '^[^/]*/[^/]*/(.*)$') = {renderer_version} \
             AND (r.state = 'queued' OR (r.state = 'rendering' AND r.claimed_at < now() - make_interval(secs => {timeout}))) \
             AND r.attempts < {attempts} AND ({text_layout} OR r.renderer NOT LIKE '%+text/%') \
             AND NOT EXISTS (SELECT 1 FROM projects p WHERE p.id = r.project_id AND p.deleted_at IS NOT NULL) \
           ORDER BY r.id LIMIT 1 FOR UPDATE SKIP LOCKED) \
         RETURNING *"
    )
    .select_one_as()
    .await
}

/// Record that render `id`'s organization, project and every build waiting on it were served now.
async fn served(id: i64) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO render_turns (kind, id, served_at) \
         SELECT kind, key, clock_timestamp() FROM (SELECT DISTINCT kind, key FROM renders r, LATERAL ( \
           SELECT 'organization' AS kind, \
             COALESCE((SELECT p.organization_id FROM projects p WHERE p.id = r.project_id), 0) AS key \
           UNION ALL SELECT 'project', r.project_id \
           UNION ALL SELECT 'build', COALESCE(r.made_by_build_id, 0) \
           UNION ALL SELECT 'build', s.build_id FROM snapshots s WHERE s.render_id = r.id \
           UNION ALL SELECT 'build', g.build_id FROM snapshots s \
             JOIN build_groups g ON g.source_build_id = s.build_id AND g.key = s.group_key WHERE s.render_id = r.id) k \
         WHERE r.id = {id} AND key IS NOT NULL) served \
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
