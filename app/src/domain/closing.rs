//! Closing a branch's builds when nobody will review them: its pull request closed or merged, or the branch deleted,
//! and reopening them with the pull request.

use laravel::db;

/// The warning on a build closed because its pull request was closed without merging.
pub const CLOSED_PULL_REQUEST: &str = "Closed without review: the pull request was closed without merging.";
/// The same, for a build whose branch was deleted.
pub const CLOSED_BRANCH_DELETED: &str = "Closed without review: the branch was deleted.";
/// The same, for a build whose pull request merged while it waited: the base branch's build shows what merged.
pub const CLOSED_MERGED: &str = "Closed without review: the pull request merged.";

/// A branch's pull request closed without merging (`why` `pull_request`), merged (`merged`: the branch may live on, but
/// its builds no longer wait for anyone) or the branch deleted (`branch_deleted`): its
/// builds waiting for review in this project stop waiting, and their checks and pull request comment say so
/// (`BuildChanged`). Idempotent: a closed build isn't closed again. Returns how many.
///
/// # Errors
/// On a database error.
pub async fn close_branch(project_id: i64, branch: &str, why: &str) -> laravel::Result<usize> {
    let note = match why {
        "branch_deleted" => CLOSED_BRANCH_DELETED,
        "merged" => CLOSED_MERGED,
        _ => CLOSED_PULL_REQUEST,
    };
    let ids: Vec<i64> = db::query!(
        "UPDATE builds SET review_state = 'closed', warnings = warnings || jsonb_build_array({note}::TEXT), \
           updated_at = now() \
         WHERE project_id = {project_id} AND branch = {branch} AND review_state = 'pending' RETURNING id"
    )
    .select_as()
    .await?;
    for id in &ids {
        crate::events::BuildChanged { build_id: *id }.dispatch().await?;
    }
    Ok(ids.len())
}

/// A closed pull request reopened: its branch's newest closed build waits for review again (older ones stay closed:
/// the newest covers them), without the closing warning. Idempotent: with no closed build, nothing changes. Returns
/// how many (0 or 1).
///
/// # Errors
/// On a database error.
pub async fn reopen_branch(project_id: i64, branch: &str) -> laravel::Result<usize> {
    let (pull_request, deleted) = (CLOSED_PULL_REQUEST, CLOSED_BRANCH_DELETED);
    let id: Option<i64> = db::query!(
        "UPDATE builds SET review_state = 'pending', updated_at = now(), \
           warnings = COALESCE((SELECT jsonb_agg(w) FROM jsonb_array_elements(warnings) w \
             WHERE w NOT IN (to_jsonb({pull_request}::TEXT), to_jsonb({deleted}::TEXT))), '[]'::jsonb) \
         WHERE id = (SELECT id FROM builds WHERE project_id = {project_id} AND branch = {branch} \
           AND review_state = 'closed' AND covered_by_build_id IS NULL ORDER BY id DESC LIMIT 1) \
         RETURNING id"
    )
    .scalar()
    .await?;
    if let Some(id) = id {
        crate::events::BuildChanged { build_id: id }.dispatch().await?;
    }
    Ok(usize::from(id.is_some()))
}
