//! A pull request's change made only of a merged pull request's approved change is approved as that one's
//! (`domain::matched`): #763's journeys build 5345 asked again for 17 homepage shots whose only change was #768's
//! approved sentence, over #763's own approved logo (11 Dec 2026). Anything more waits for a review.

use app::models::Build;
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
