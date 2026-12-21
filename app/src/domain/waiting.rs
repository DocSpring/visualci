//! Which builds the waiting lists (`list_builds waiting_for_review`, `whoami`) leave out though they're still pending.

use laravel::db;

use crate::models::Build;

/// The review states of a newer build that waits in an older one's place, or settled it: pending, approved or rejected
/// (`reviews::supersede_older` settles the older builds on either verdict), or approved on its own. A newer build whose
/// snapshots failed (`none`) never asks for a review, so the older one still waits; so does one superseded or closed.
const TAKES_ITS_PLACE: [&str; 4] = ["pending", "approved", "auto_approved", "rejected"];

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
    let places: Vec<&str> = TAKES_ITS_PLACE.to_vec();
    db::query!(
        "SELECT b.id FROM builds b WHERE b.id IN ({...ids}) AND EXISTS (SELECT 1 FROM builds n \
           WHERE n.project_id = b.project_id AND n.branch = b.branch AND n.name = b.name \
             AND n.environment = b.environment AND n.mode = b.mode AND n.id > b.id AND n.state = 'completed' \
             AND n.covered_by_build_id IS NULL AND n.review_state IN ({...places}) \
             AND (b.mode <> 'local' OR n.created_by_user_id IS NOT DISTINCT FROM b.created_by_user_id)) \
           OR b.covered_by_build_id IS NOT NULL"
    )
    .select_as::<i64>()
    .await
    .map(|ids| ids.into_iter().collect())
}

/// Of these builds, the pending ones a newer build replaced ([`replaced`], reruns aside), each with the number of the
/// newest completed build of its suite on its branch: the one that waits in its place. Approving that build settles
/// the older ones on its history (`reviews::supersede_older`), so the build list shows "covered by #N" rather than a
/// row of "needs review" (netizencrane's main builds 5, 7 and 9 behind 11, all against baseline 4, 21 Dec 2026).
///
/// # Errors
/// On a database error.
pub async fn replaced_by(builds: &[Build]) -> laravel::Result<std::collections::HashMap<i64, i32>> {
    let ids: Vec<i64> = builds
        .iter()
        .filter(|b| b.review_state == "pending" && b.covered_by_build_id.is_none())
        .map(|b| b.id)
        .collect();
    if ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let places: Vec<&str> = TAKES_ITS_PLACE.to_vec();
    let rows = db::query!(
        "SELECT b.id, n.number FROM builds b CROSS JOIN LATERAL (SELECT n.number FROM builds n \
           WHERE n.project_id = b.project_id AND n.branch = b.branch AND n.name = b.name \
             AND n.environment = b.environment AND n.mode = b.mode AND n.id > b.id AND n.state = 'completed' \
             AND n.covered_by_build_id IS NULL AND n.review_state IN ({...places}) \
             AND (b.mode <> 'local' OR n.created_by_user_id IS NOT DISTINCT FROM b.created_by_user_id) \
           ORDER BY n.id DESC LIMIT 1) n \
         WHERE b.id IN ({...ids})"
    )
    .select()
    .await?;
    Ok(rows.iter().filter_map(|r| Some((r.try_get::<i64>("id").ok()?, r.try_get::<i32>("number").ok()?))).collect())
}
