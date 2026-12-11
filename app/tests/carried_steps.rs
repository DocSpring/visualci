//! What a change approved in steps carries, and what it doesn't (`domain::carried_chain`, the review of #797): every
//! step's approver must still approve, only reviews are steps, a step under the threshold is no step, and one pull
//! request's steps never join another's.

use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{GREEN, RED, World, grey_box, review_as, reviewer, snapshot, world};

const BLUE: [u8; 3] = [0, 0, 255];
const PURPLE: [u8; 3] = [128, 0, 128];

fn queue(pr: i32) -> String {
    format!("gh-readonly-queue/main/pr-{pr}-{}", "b".repeat(40))
}

/// A build of pull request `pr` (into `base`) on `branch` at `sha` with the home page `color`, finished.
async fn pr_build(
    app: &Application,
    w: &World,
    (sha, branch, base, pr): (&str, &str, &str, i32),
    parents: &[&str],
    color: [u8; 3],
    config: serde_json::Value,
) -> app::models::Build {
    let id = Box::pin(w.start(app, sha, branch, Some((base, Some(pr))), parents, &[("web/home", color)], config)).await;
    Box::pin(w.finish(app, &id)).await
}

/// A second member with Write, Bob.
async fn bob(w: &World) -> laravel::Result<app::models::User> {
    let (pid, email) = (laravel::str::uuid7(), format!("bob-{}@example.com", laravel::str::uuid7()));
    let user = laravel::model::create!(app::models::User { pid: pid, name: "Bob", email: email, staff: false }).await?;
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    app::testing::fixtures::member(&org, &user, "member").await?;
    Ok(user)
}

#[laravel::test]
async fn a_step_whose_approver_cant_approve_carries_nothing(app: Application) -> laravel::Result<()> {
    Box::pin(cant_approve(app)).await
}

async fn cant_approve(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let (ada, bob) = (reviewer(&w).await?, bob(&w).await?);
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    // Bob approves the blue step, Ada the purple one; then Bob goes on the can't-approve list
    let blue = pr_build(&app, &w, ("a1", "feat-a", "main", 5), &["m1", "m0"], BLUE, json!({})).await;
    review_as(blue, Some(bob.id), "approve", &[]).await?;
    let purple = pr_build(&app, &w, ("a2", "feat-a", "main", 5), &["a1", "m1", "m0"], PURPLE, json!({})).await;
    review_as(purple, Some(ada.id), "approve", &[]).await?;
    let (project_id, bob_id) = (w.project.id, bob.id);
    db::query!("INSERT INTO approval_rules (project_id, list, user_id) VALUES ({project_id}, 'blocked', {bob_id})")
        .update()
        .await?;
    // Ada saw only blue to purple: purple over red waits
    let q = w.build(&app, "q0", &queue(5), &["m1", "m0"], &[("web/home", PURPLE)]).await;
    assert_eq!(q.review_state, "pending");
    assert_eq!(snapshot(&q, "web/home").await?.review, None);
    Ok(())
}

/// A carried approval is no step: only a review's baseline row is. Here the red to blue step is left with only the
/// carried row of a rebased build (its review's own row gone, as if withdrawn without a rejection).
#[laravel::test]
async fn a_carried_approval_is_no_step(app: Application) -> laravel::Result<()> {
    Box::pin(carried_is_no_step(app)).await
}

async fn carried_is_no_step(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let blue = pr_build(&app, &w, ("a1", "feat-a", "main", 5), &["m1", "m0"], BLUE, json!({})).await;
    review_as(blue.clone(), Some(ada.id), "approve", &[]).await?;
    // Rebased onto a newer main (red still): blue over red carries, as a carried row
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let rebased = pr_build(&app, &w, ("a2", "feat-a", "main", 5), &["m2", "m1", "m0"], BLUE, json!({})).await;
    assert_eq!(rebased.review_state, "approved");
    let blue_id = blue.id;
    db::query!("DELETE FROM baselines WHERE build_id = {blue_id}").update().await?;
    // Then purple over blue, approved
    let purple = pr_build(&app, &w, ("a3", "feat-a", "main", 5), &["a2", "m2", "m1", "m0"], PURPLE, json!({})).await;
    review_as(purple, Some(ada.id), "approve", &[]).await?;
    let q = w.build(&app, "q0", &queue(5), &["m2", "m1", "m0"], &[("web/home", PURPLE)]).await;
    assert_eq!(q.review_state, "pending");
    Ok(())
}

/// Two steps each under the threshold can't add up to a change over it that carries: neither is an approved changed
/// snapshot, so neither is a step, and the queue build, compared with main's version, shows the whole change for review.
/// (The pull request's own second build compares with its first, unchanged, version, so it passes: the queue catches it.)
#[laravel::test]
async fn steps_under_the_threshold_dont_add_up_unreviewed(app: Application) -> laravel::Result<()> {
    Box::pin(under_threshold(app)).await
}

async fn under_threshold(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let threshold = json!({ "config": { "threshold": 0.1 } });
    // Main's visualci.yml has the threshold too, so the pull request's settings are no change to review
    let id =
        Box::pin(w.start(&app, "m1", "main", None, &["m0"], &[("web/home", grey_box(0))], threshold.clone())).await;
    Box::pin(w.finish(&app, &id)).await;
    // 20 levels darker, then 20 more: each under 0.1 (a grey delta of about 200 of the 352 it allows)
    for (sha, parents, darker) in [("a1", vec!["m1", "m0"], 20), ("a2", vec!["a1", "m1", "m0"], 40)] {
        let b = pr_build(&app, &w, (sha, "feat-a", "main", 5), &parents, grey_box(darker), threshold.clone()).await;
        assert_ne!(snapshot(&b, "web/home").await?.state, "changed", "{sha} is under the threshold");
    }
    // 40 levels darker than main's is over it: the queue build waits for review
    let id =
        Box::pin(w.start(&app, "q0", &queue(5), None, &["m1", "m0"], &[("web/home", grey_box(40))], threshold)).await;
    let q = Box::pin(w.finish(&app, &id)).await;
    let home = snapshot(&q, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref(), q.review_state.as_str()), ("changed", None, "pending"));
    Ok(())
}

/// Pull request 5, stacked on 6, approved green to purple; 6 approved red to green. 5's queue entry behind 6's, built
/// while 6's entry still waited, shows purple over main's red: the two pull requests' steps cover it, but splicing them
/// isn't what anyone approved, and it waits.
#[laravel::test]
async fn two_pull_requests_steps_never_join(app: Application) -> laravel::Result<()> {
    Box::pin(never_join(app)).await
}

async fn never_join(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    let main = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let green = pr_build(&app, &w, ("b1", "feat-b", "main", 6), &["m1", "m0"], GREEN, json!({})).await;
    // 6's queue entry, built before 6's approval: it waits, and isn't the base of the entry behind it
    let q6 = w.build(&app, "q6", &queue(6), &["m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(q6.review_state, "pending");
    review_as(green, Some(ada.id), "approve", &[]).await?;
    let purple = pr_build(&app, &w, ("a1", "feat-a", "feat-b", 5), &["b1", "m1", "m0"], PURPLE, json!({})).await;
    let home = snapshot(&purple, "web/home").await?;
    assert_eq!(home.state, "changed", "purple over 6's green");
    review_as(purple, Some(ada.id), "approve", &[]).await?;
    let q5 = w.build(&app, "q5", &queue(5), &["q6", "m1", "m0"], &[("web/home", PURPLE)]).await;
    let home = snapshot(&q5, "web/home").await?;
    let base = home.base_snapshot_id.expect("a base");
    let base = app::models::Snapshot::find_or_fail(base).await?;
    assert_eq!(base.build_id, main.id, "over main's red");
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None));
    Ok(())
}
