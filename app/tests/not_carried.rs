//! Why a merge queue build's change waits although its pull request approved that snapshot (`domain::not_carried`):
//! the base branch changed it after the pull request's build, the pull request approved it in steps that no longer lead
//! back to the base, or another version. Steps that do lead back carry (`domain::carried_chain`).

use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{GREEN, RED, review_as, reviewer, snapshot, world};

const BLUE: [u8; 3] = [0, 0, 255];
const PURPLE: [u8; 3] = [128, 0, 128];
const WHITE: [u8; 3] = [255, 255, 255];

fn queue(pr: i32) -> String {
    format!("gh-readonly-queue/main/pr-{pr}-{}", "b".repeat(40))
}

/// A pull request's build over main's `m1` with the home page in `color`, approved by `reviewer`.
async fn approved_pr(
    app: &Application,
    w: &crate::baselines::World,
    reviewer: i64,
    (commit, branch, pr): (&str, &str, i32),
    color: [u8; 3],
) -> laravel::Result<app::models::Build> {
    let at = Some(("main", Some(pr)));
    let id = Box::pin(w.start(app, commit, branch, at, &["m1", "m0"], &[("web/home", color)], json!({}))).await;
    let build = Box::pin(w.finish(app, &id)).await;
    review_as(build.clone(), Some(reviewer), "approve", &[]).await?;
    Ok(build)
}

/// Main's home page red at `m1`, and pull request 5's turning it blue, approved by Ada on its build.
async fn five_approved(
    app: &Application,
) -> laravel::Result<(crate::baselines::World, app::models::User, app::models::Build)> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let theirs = approved_pr(app, &w, ada.id, ("a1", "feat-a", 5), BLUE).await?;
    Ok((w, ada, theirs))
}

#[laravel::test]
async fn a_queue_change_that_didnt_carry_says_why(app: Application) -> laravel::Result<()> {
    Box::pin(says_why(app)).await
}

async fn says_why(app: Application) -> laravel::Result<()> {
    let (w, ada, theirs) = five_approved(&app).await?;

    // The queue build over the same base, with other content: 5 approved another version
    let other = w.build(&app, "q0", &queue(5), &["m1", "m0"], &[("web/home", WHITE)]).await;
    let hint = app::domain::not_carried::of_build(&other).await?;
    let home = snapshot(&other, "web/home").await?;
    assert_eq!(home.review, None);
    let n = hint.get(&home.id).expect("a hint");
    assert_eq!(n.reason, "version");
    let label = format!("PR #5's approval didn't carry over: build #{} approved another version", theirs.number);
    assert_eq!(n.label, label);

    // Main turns it green since: the queue build shows 5's change over a version nobody reviewed it on
    let main = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    review_as(main, Some(ada.id), "approve", &[]).await?;
    let q = w.build(&app, "q1", &queue(5), &["m2", "m1", "m0"], &[("web/home", PURPLE)]).await;
    assert_eq!(q.review_state, "pending");
    let home = snapshot(&q, "web/home").await?;
    let n = app::domain::not_carried::of_build(&q).await?.remove(&home.id).expect("a hint");
    let label = format!("PR #5's approval didn't carry over: main changed this after build #{}", theirs.number);
    assert_eq!((n.reason, n.label.clone()), ("base", label.clone()));
    // The check says so too
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let check = app::forge::checks::check_for(&q, &w.project, &org).await?;
    assert!(check.summary.contains(&format!("{label}.")), "{}", check.summary);

    // A change the pull request approved as it is carries, with no hint
    let carried = w.build(&app, "q2", &queue(5), &["m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(carried.review_state, "approved");
    assert!(app::domain::not_carried::of_build(&carried).await?.is_empty());
    Ok(())
}

/// Queue build #5527 (11 Dec 2026): PR #796's change, approved in two steps (builds #5523 and #5525), waited for review
/// again. Every pixel that differs between main's version and the queue's is in one of the steps, so the approval
/// carries (`domain::carried_chain`).
#[laravel::test]
async fn a_change_approved_in_steps_carries(app: Application) -> laravel::Result<()> {
    Box::pin(steps_carry(app)).await
}

async fn steps_carry(app: Application) -> laravel::Result<()> {
    let (w, _, _) = two_steps(&app).await?;
    // The queue build (a squash onto main) shows purple over main's red: the two steps cover it
    let q = w.build(&app, "q0", &queue(5), &["m1", "m0"], &[("web/home", PURPLE)]).await;
    assert_eq!(q.review_state, "approved");
    let home = snapshot(&q, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", Some("approved")));
    assert!(app::domain::not_carried::of_build(&q).await?.is_empty());
    // The pull request's own build after a rebase onto a newer main build (red still) shows the same over main's red,
    // and carries the same way
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let id = Box::pin(w.start(
        &app,
        "a3",
        "feat-a",
        Some(("main", Some(5))),
        &["m2", "m1", "m0"],
        &[("web/home", PURPLE)],
        json!({}),
    ))
    .await;
    let rebased = Box::pin(w.finish(&app, &id)).await;
    let home = snapshot(&rebased, "web/home").await?;
    assert_eq!((home.state.as_str(), rebased.review_state.as_str()), ("changed", "approved"));
    // Other content over red still waits: the steps lead to purple, not white
    let other = w.build(&app, "q1", &queue(5), &["m1", "m0"], &[("web/home", WHITE)]).await;
    assert_eq!(other.review_state, "pending");
    Ok(())
}

/// A step rejected since its approval breaks the chain: purple over red waits, and the notice says the pull request
/// approved it in steps.
#[laravel::test]
async fn a_change_approved_in_steps_one_rejected_since_waits(app: Application) -> laravel::Result<()> {
    Box::pin(steps_broken(app)).await
}

async fn steps_broken(app: Application) -> laravel::Result<()> {
    let (w, ada, [first, theirs]) = two_steps(&app).await?;
    review_as(first, Some(ada.id), "reject", &[]).await?;
    let q = w.build(&app, "q0", &queue(5), &["m1", "m0"], &[("web/home", PURPLE)]).await;
    let home = snapshot(&q, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None));
    let n = app::domain::not_carried::of_build(&q).await?.remove(&home.id).expect("a hint");
    let why = format!("build #{} approved it over the pull request's own earlier version", theirs.number);
    assert_eq!((n.reason, n.label), ("steps", format!("PR #5's approval didn't carry over: {why}")));
    Ok(())
}

/// Main's home page red at `m1`, and pull request 5 turning it blue, then purple, each approved by Ada on its build.
async fn two_steps(
    app: &Application,
) -> laravel::Result<(crate::baselines::World, app::models::User, [app::models::Build; 2])> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let mut steps = Vec::new();
    for (sha, parents, color) in [("a1", vec!["m1", "m0"], BLUE), ("a2", vec!["a1", "m1", "m0"], PURPLE)] {
        let id =
            Box::pin(w.start(app, sha, "feat-a", Some(("main", Some(5))), &parents, &[("web/home", color)], json!({})))
                .await;
        let b = Box::pin(w.finish(app, &id)).await;
        review_as(b.clone(), Some(ada.id), "approve", &[]).await?;
        steps.push(b);
    }
    let steps = <[_; 2]>::try_from(steps).map_err(|_| laravel::Error::msg("two steps"))?;
    Ok((w, ada, steps))
}

/// Queue build #3551 (8 Dec 2026): PR #535's change waited over the build page PR #536 had reworked and merged since.
/// The notice names the pull request whose merge changed it, so the reviewer knows which two changes meet.
#[laravel::test]
async fn a_change_another_merged_pr_reworked_names_that_pr(app: Application) -> laravel::Result<()> {
    let (w, ada, theirs) = five_approved(&app).await?;
    // Pull request 6 turns it green, approved and merged first
    approved_pr(&app, &w, ada.id, ("b1", "feat-b", 6), GREEN).await?;
    app::domain::baselines::record_merge(w.project.id, "feat-b", "main", "m2", Some("b1")).await?;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    // 5's queue entry over it shows both, which nobody reviewed together
    let q = w.build(&app, "q1", &queue(5), &["m2", "m1", "m0"], &[("web/home", PURPLE)]).await;
    assert_eq!(q.review_state, "pending");
    let home = snapshot(&q, "web/home").await?;
    let n = app::domain::not_carried::of_build(&q).await?.remove(&home.id).expect("a hint");
    let label =
        format!("PR #5's approval didn't carry over: PR #6 changed this on main after build #{}", theirs.number);
    assert_eq!((n.reason, n.label), ("base", label.clone()));
    assert_eq!(app::domain::not_carried::summary(&q).await?, Some(format!("{label}.")));
    // Main building on it unchanged again leaves the merged pull request's version the base: still named
    w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    let q = w.build(&app, "q2", &queue(5), &["m3", "m2", "m1", "m0"], &[("web/home", PURPLE)]).await;
    let home = snapshot(&q, "web/home").await?;
    let n = app::domain::not_carried::of_build(&q).await?.remove(&home.id).expect("a hint");
    assert_eq!((n.reason, n.label), ("base", label));
    Ok(())
}

/// Queue build #5192 (10 Dec 2026): PR #750's change, approved in two steps, didn't carry, and the notice blamed
/// PR #733 "after build #5188" though #733 had merged hours before. Main's version of the page was the one #733's
/// queue build uploaded, so the notice took that merged queue entry for one still ahead in the queue.
#[laravel::test]
async fn a_merged_queue_entry_on_main_is_mains_not_one_ahead(app: Application) -> laravel::Result<()> {
    Box::pin(merged_queue_entry(app)).await
}

async fn merged_queue_entry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    // Pull request 6 turns it green, approved, and merges through the queue: main moves to its queue commit
    approved_pr(&app, &w, ada.id, ("b1", "feat-b", 6), GREEN).await?;
    let q6 = w.build(&app, "q6", &queue(6), &["m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(q6.review_state, "approved");
    app::domain::baselines::record_merge(w.project.id, "feat-b", "main", "q6", Some("b1")).await?;
    w.build(&app, "q6", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.build(&app, "m3", "main", &["q6", "m1", "m0"], &[("web/home", GREEN)]).await;
    // Pull request 7, approved over main's red before 6 merged, is named as meeting 6's merged change
    let sevens = approved_pr(&app, &w, ada.id, ("c1", "feat-c", 7), BLUE).await?;
    let q7 = w.build(&app, "q7", &queue(7), &["m3", "q6", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&q7, "web/home").await?;
    let n = app::domain::not_carried::of_build(&q7).await?.remove(&home.id).expect("a hint");
    let label =
        format!("PR #7's approval didn't carry over: PR #6 changed this on main after build #{}", sevens.number);
    assert_eq!((n.reason, n.label), ("base", label));
    // Pull request 5 turns it blue, then purple, each approved on its build
    let mut steps = Vec::new();
    for (sha, parents, color) in
        [("a1", vec!["m3", "q6", "m1", "m0"], BLUE), ("a2", vec!["a1", "m3", "q6", "m1", "m0"], PURPLE)]
    {
        let id = Box::pin(w.start(
            &app,
            sha,
            "feat-a",
            Some(("main", Some(5))),
            &parents,
            &[("web/home", color)],
            json!({}),
        ))
        .await;
        let b = Box::pin(w.finish(&app, &id)).await;
        review_as(b.clone(), Some(ada.id), "approve", &[]).await?;
        steps.push(b);
    }
    // Its blue step rejected since (steps that lead back would carry, `carried_chain`)
    let [first, theirs] = <[_; 2]>::try_from(steps).expect("two steps");
    review_as(first, Some(ada.id), "reject", &[]).await?;
    let q = w.build(&app, "q5", &queue(5), &["m3", "q6", "m1", "m0"], &[("web/home", PURPLE)]).await;
    let home = snapshot(&q, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None));
    let n = app::domain::not_carried::of_build(&q).await?.remove(&home.id).expect("a hint");
    let why = format!("build #{} approved it over the pull request's own earlier version", theirs.number);
    assert_eq!((n.reason, n.label), ("steps", format!("PR #5's approval didn't carry over: {why}")));
    Ok(())
}

/// A pull request still ahead in the queue, its entry not merged yet, is named as the one that changed the snapshot.
#[laravel::test]
async fn a_change_a_pr_ahead_in_the_queue_made_names_that_pr(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    // Pull request 6 turns it green, approved, and is queued, not merged yet; then 5 turns it blue, approved, and is
    // queued behind it
    approved_pr(&app, &w, ada.id, ("b1", "feat-b", 6), GREEN).await?;
    let q6 = w.build(&app, "q6", &queue(6), &["m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(q6.review_state, "approved");
    let theirs = approved_pr(&app, &w, ada.id, ("a1", "feat-a", 5), BLUE).await?;
    // 5's entry behind it shows 5's blue over 6's green, which nobody reviewed
    let q = w.build(&app, "q5", &queue(5), &["q6", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&q, "web/home").await?;
    let n = app::domain::not_carried::of_build(&q).await?.remove(&home.id).expect("a hint");
    let label = format!("PR #5's approval didn't carry over: PR #6 changed this after build #{}", theirs.number);
    assert_eq!((n.reason, n.label), ("queue", label));
    Ok(())
}
