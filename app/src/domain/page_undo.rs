//! Undoing a page review in the build it was made in (Nathan, 9 Dec 2026): the toast's Undo after "Also accept this
//! version" or "Always ignore changes in these areas". It removes what the action added (the variant or the ignored
//! change this page matched) and puts the page, and its snapshot, back to changed, so the build waits for review again.
//! A variant or ignored change made on another snapshot (the same change accepted in another build first) stays: this
//! page's action added nothing, so undoing it only puts the page back.

use laravel::db;
use laravel::model::update;

use crate::models::{Build, Diff, Snapshot, SnapshotPage};

/// Undo the page's `variant` or `ignore`. An error message when the page isn't in that action's state.
///
/// # Errors
/// On a database error.
pub async fn undo(
    snapshot: Snapshot,
    build: Build,
    project_id: i64,
    position: i32,
    action: &str,
) -> laravel::Result<Result<Build, String>> {
    let state = match action {
        "variant" => "variant",
        "ignore" => "ignored",
        _ => return Ok(Err("action must be variant or ignore".into())),
    };
    let Some(mut page) = SnapshotPage::query()
        .filter(SnapshotPage::snapshot_id.eq(snapshot.id) & SnapshotPage::position.eq(position))
        .first()
        .await?
    else {
        return Ok(Err("no such page".into()));
    };
    if page.state != state {
        return Ok(Err(format!("the page isn't {state}")));
    }
    let (name, platform, index) = (snapshot.name.as_str(), snapshot.platform.as_str(), page.head_index.unwrap_or(0));
    let made_on = snapshot.id;
    if action == "variant" {
        let image = page.head_image.clone().unwrap_or_default();
        db::query!(
            "DELETE FROM variants WHERE project_id = {project_id} AND name = {name} AND platform = {platform} \
             AND page_index = {index} AND image = {image} AND snapshot_id = {made_on}"
        )
        .delete()
        .await?;
    } else if let Some(fingerprint) = match page.diff_id {
        Some(id) => Diff::find(id).await?.and_then(|d| d.fingerprint),
        None => None,
    } {
        db::query!(
            "DELETE FROM ignored_changes WHERE project_id = {project_id} AND name = {name} \
             AND platform = {platform} AND page_index = {index} AND fingerprint = {fingerprint} \
             AND snapshot_id = {made_on}"
        )
        .delete()
        .await?;
    }
    update!(page { state: "changed" }).await?;
    let id = snapshot.id;
    db::query!(
        "UPDATE snapshots SET state = CASE WHEN state IN ('ignored', 'unchanged') THEN 'changed' ELSE state END, \
         updated_at = now() WHERE id = {id}"
    )
    .update()
    .await?;
    Ok(Ok(super::processing::recount(build).await?))
}
