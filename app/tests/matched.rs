//! A pull request's change made only of a merged pull request's approved change is approved as that one's
//! (`domain::matched`): #763's journeys build 5345 asked again for 17 homepage shots whose only change was #768's
//! approved sentence, over #763's own approved logo (11 Dec 2026). Anything more waits for a review.

use app::models::Build;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{World, boxes, review_as, reviewer, snapshot, world};

/// Pull request `pr`'s finished CI build at `commit` on `branch`, with these ancestors, showing `bits`.
async fn pr_build(
    w: &World,
    app: &Application,
    (pr, commit, branch): (i32, &str, &str),
    parents: &[&str],
    bits: u8,
) -> Build {
    let files = [("web/home", boxes(bits))];
    let id = Box::pin(w.start(app, commit, branch, Some(("main", Some(pr))), parents, &files, json!({}))).await;
    Box::pin(w.finish(app, &id)).await
}

/// Main at m1 (a white page). Pull request 5 adds a blue box (bit 1), approved when `own_approved`. Pull request 6 adds
/// a green one (bit 2), approved, and merges through the queue: main builds its queue commit q1. Returns pull request
/// 6's build.
async fn merged_beside(w: &World, app: &Application, own_approved: bool) -> laravel::Result<Build> {
    let ada = reviewer(w).await?;
    w.build(app, "m1", "main", &["m0"], &[("web/home", boxes(0))]).await;
    let own = pr_build(w, app, (5, "a1", "feat-a"), &["m1", "m0"], 1).await;
    if own_approved {
        review_as(own, Some(ada.id), "approve", &[]).await?;
    }
    let theirs = pr_build(w, app, (6, "b1", "feat-b"), &["m1", "m0"], 2).await;
    let theirs = review_as(theirs, Some(ada.id), "approve", &[]).await?;
    let queue = format!("gh-readonly-queue/main/pr-6-{}", "b".repeat(40));
    let q1 = w.build(app, "q1", &queue, &["m1", "m0"], &[("web/home", boxes(2))]).await;
    assert_eq!(q1.review_state, "approved", "carried from pull request 6");
    w.build(app, "q1", "main", &["m1", "m0"], &[("web/home", boxes(2))]).await;
    Ok(theirs)
}

#[laravel::test]
async fn main_s_approved_change_over_the_pull_request_s_own_approved_one_is_approved(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(settles(app)).await
}

async fn settles(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let theirs = merged_beside(&w, &app, true).await?;
    // Pull request 5's CI runs on its merge with main, in a shallow clone: both boxes, compared with its own approved
    // blue box
    let ours = pr_build(&w, &app, (5, "a2", "feat-a"), &["a1", "m1", "m0"], 1 | 2).await;
    let home = snapshot(&ours, "web/home").await?;
    let base = ours.base_build_id;
    assert_eq!((home.state.as_str(), home.matches_build_id), ("changed", Some(theirs.id)), "base {base:?}");
    assert_eq!(home.review.as_deref(), Some("approved"), "the green box is 6's approved change");
    assert_eq!(ours.review_state, "approved", "nothing waits for a review");

    // Rejecting 6's build withdraws it: the change waits again
    let rejected = review_as(theirs, None, "reject", &[]).await?;
    let unsettled = app::domain::inherited::unsettle_on_rejection(&rejected).await?;
    assert_eq!(unsettled, vec![ours.id]);
    assert_eq!(snapshot(&ours, "web/home").await?.review, None);
    Ok(())
}

#[laravel::test]
async fn a_change_beyond_the_merged_one_waits(app: Application) -> laravel::Result<()> {
    Box::pin(beyond(app)).await
}

async fn beyond(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    merged_beside(&w, &app, true).await?;
    // A yellow box too, which nobody approved
    let ours = pr_build(&w, &app, (5, "a2", "feat-a"), &["a1", "m1", "m0"], 1 | 2 | 4).await;
    let home = snapshot(&ours, "web/home").await?;
    assert_eq!((home.matches_build_id, home.review), (None, None));
    assert_ne!(ours.review_state, "approved");
    Ok(())
}

#[laravel::test]
async fn a_match_over_the_pull_request_s_unreviewed_change_waits(app: Application) -> laravel::Result<()> {
    Box::pin(unreviewed(app)).await
}

async fn unreviewed(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    merged_beside(&w, &app, false).await?;
    // Nobody approved the blue box: approving the picture would approve it too. (It compares with main's page, so the
    // blue box is in the change; `matched::settle` also refuses a match over a version no baseline holds.)
    let ours = pr_build(&w, &app, (5, "a2", "feat-a"), &["a1", "m1", "m0"], 1 | 2).await;
    let home = snapshot(&ours, "web/home").await?;
    assert_eq!(home.review, None);
    assert_ne!(ours.review_state, "approved");
    Ok(())
}

/// The approval a match settles with is the server's own record of it, for this project and the matched build: an
/// uploader's `meta` (a re-upload after the match was found) or a row from another project settles nothing.
#[laravel::test]
async fn a_match_pointing_at_another_approval_settles_nothing(app: Application) -> laravel::Result<()> {
    Box::pin(forged(app)).await
}

async fn forged(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let theirs = merged_beside(&w, &app, true).await?;
    let ours = pr_build(&w, &app, (5, "a2", "feat-a"), &["a1", "m1", "m0"], 1 | 2 | 4).await;
    let home = snapshot(&ours, "web/home").await?.id;
    // Another project's change approved by review, as a project token may
    let other = world().await?;
    other.build(&app, "o1", "main", &["o0"], &[("web/home", boxes(0))]).await;
    let approved = pr_build(&other, &app, (1, "p1", "feat-o"), &["o1", "o0"], 2).await;
    review_as(approved, None, "approve", &[]).await?;
    let other_project = other.project.id;
    let elsewhere: Option<i64> =
        db::query!("SELECT id FROM baselines WHERE project_id = {other_project} AND approval = 'review' LIMIT 1")
            .scalar()
            .await?;
    let elsewhere = elsewhere.expect("an approved row");
    let settle = async || app::domain::matched::settle(&app::models::Build::find_or_fail(ours.id).await?).await;

    // The uploader's meta names it, beside a match the server recorded
    let matched = theirs.id;
    db::query!(
        "UPDATE snapshots SET matches_build_id = {matched}, \
           meta = meta || jsonb_build_object('matches_baseline', {elsewhere}) WHERE id = {home}"
    )
    .update()
    .await?;
    assert_eq!(settle().await?, 0, "meta is the uploader's");
    // Even the server's column pointing at another project's row
    db::query!("UPDATE snapshots SET matches_baseline_id = {elsewhere} WHERE id = {home}").update().await?;
    assert_eq!(settle().await?, 0, "another project's approval");
    assert_eq!(snapshot(&ours, "web/home").await?.review, None);
    Ok(())
}

/// The approval goes to main with the pull request's merge, as a reviewer's would (`baselines::record_merge`): an
/// `inherited` approval stays behind, and main's builds would ask again for the pull request's own change.
#[laravel::test]
async fn the_approval_goes_to_main_with_the_pull_request_s_merge(app: Application) -> laravel::Result<()> {
    Box::pin(merges(app)).await
}

async fn merges(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    merged_beside(&w, &app, true).await?;
    let ours = pr_build(&w, &app, (5, "a2", "feat-a"), &["a1", "m1", "m0"], 1 | 2).await;
    assert_eq!(ours.review_state, "approved");
    let home = snapshot(&ours, "web/home").await?.id;
    app::domain::baselines::record_merge(w.project.id, "feat-a", "main", "m3", Some("a2")).await?;
    let pid = w.project.id;
    let merged: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM baselines WHERE project_id = {pid} AND branch = 'main' AND approval = 'merged' \
           AND commit_sha = 'm3' AND snapshot_id = {home}"
    )
    .scalar()
    .await?;
    assert_eq!(merged, Some(1), "the picture both boxes make is main's with the merge");
    Ok(())
}

/// A page the change adds or removes has no diff to compare with the merged change: it's one nobody approved, so the
/// snapshot doesn't match, and waits.
#[laravel::test]
async fn a_page_added_beside_a_matching_page_doesnt_match(app: Application) -> laravel::Result<()> {
    Box::pin(added_page(app)).await
}

async fn added_page(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    merged_beside(&w, &app, true).await?;
    let ours = pr_build(&w, &app, (5, "a2", "feat-a"), &["a1", "m1", "m0"], 1 | 2).await;
    let home = snapshot(&ours, "web/home").await?.id;
    // The same change with a second page added after it (an inserted page: changed, with no diff), matched again
    db::query!(
        "UPDATE snapshots SET matches_build_id = NULL, matches_baseline_id = NULL, review = NULL WHERE id = {home}"
    )
    .update()
    .await?;
    db::query!(
        "INSERT INTO snapshot_pages (snapshot_id, position, op, state, head_index, head_image, created_at, updated_at) \
         SELECT snapshot_id, position + 1, 'inserted', 'changed', 1, head_image, now(), now() FROM snapshot_pages \
         WHERE snapshot_id = {home} AND position = 0"
    )
    .insert()
    .await?;
    let store = app::testing::fixtures::blob_store().await?;
    assert_eq!(app::domain::matching::mark(&store, &ours).await?, 0);
    assert_eq!(snapshot(&ours, "web/home").await?.matches_build_id, None);
    Ok(())
}
