//! Which builds the waiting lists (`list_builds waiting_for_review`, `whoami`) leave out though they're still pending.

use laravel::db;

use crate::models::Build;

/// Of these builds, the ones a newer completed build of the same suite on the same branch replaced: an older commit's
/// build still marked pending (a branch pushed again before anyone reviewed it) no longer waits for anyone, and kept
/// the waiting lists full of builds nobody would review (8 Dec 2026: three of #501's, beside a merge queue build that
/// needed one). A rerun that follows another build (`covered_by_build_id`, sc-9044) holds no snapshots of its own: it
/// never replaces the build it follows, and is left out itself, since that build waits in its place.
///
/// # Errors
/// On a database error.
pub async fn replaced(builds: &[Build]) -> laravel::Result<std::collections::HashSet<i64>> {
    let ids: Vec<i64> = builds.iter().map(|b| b.id).collect();
    if ids.is_empty() {
        return Ok(std::collections::HashSet::new());
    }
    db::query!(
        "SELECT b.id FROM builds b WHERE b.id IN ({...ids}) AND EXISTS (SELECT 1 FROM builds n \
           WHERE n.project_id = b.project_id AND n.branch = b.branch AND n.name = b.name \
             AND n.environment = b.environment AND n.mode = b.mode AND n.id > b.id AND n.state = 'completed' \
             AND n.covered_by_build_id IS NULL \
             AND (b.mode <> 'local' OR n.created_by_user_id IS NOT DISTINCT FROM b.created_by_user_id)) \
           OR b.covered_by_build_id IS NOT NULL"
    )
    .select_as::<i64>()
    .await
    .map(|ids| ids.into_iter().collect())
}
