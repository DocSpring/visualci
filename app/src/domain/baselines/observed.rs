//! The build an anchor's content came from (`baselines::observed`).

use laravel::db;

use crate::models::Build;

/// The build whose content `anchor` holds: the anchor itself, or, when it sent no snapshot of its own (a subset build
/// whose jobs CI skipped: every snapshot carried forward from its base), the build it copied them from, followed back
/// through its base builds to one that sent some. A merge queue entry that skipped its suite copied a baseline from
/// before the earlier entries in its group merged, though its commit holds their changes: judging their merged
/// approvals by its commit dropped them, and main's build of that commit showed them again unapproved (fleetlayer's iOS
/// builds #3400 and #3467 over #330's approved shots, 10 Dec 2026). At most 20 steps back.
///
/// # Errors
/// On a database error.
pub async fn observed(anchor: &Build) -> laravel::Result<Build> {
    let mut build = anchor.clone();
    for _ in 0..20 {
        let id = build.id;
        let sent: Option<i32> =
            db::query!("SELECT 1 FROM snapshots WHERE build_id = {id} AND NOT carried_forward LIMIT 1")
                .scalar()
                .await?;
        let base = match (sent, build.base_build_id) {
            (None, Some(base)) if build.subset => Build::find(base).await?,
            _ => None,
        };
        let Some(base) = base else { return Ok(build) };
        build = base;
    }
    Ok(build)
}
