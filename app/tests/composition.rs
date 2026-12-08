//! A merge queue build settles by composition (`domain::composition`): a change made only of regions its group's pull
//! requests approved, with the same pixels before and after and no two pull requests' regions overlapping, needs no
//! second review. Anything else waits for a human: a region nobody approved, an overlap, or a region the base branch
//! changed since the pull request's build.

use app::models::Build;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{World, boxes, review_as, reviewer, snapshot, world};

/// A merge queue entry's branch for pull request `pr`.
fn queue(pr: i32) -> String {
    format!("gh-readonly-queue/main/pr-{pr}-{}", "c".repeat(40))
}

/// Main at m1 (a white page), then pull requests 5 and 6 from m1 with these pictures, each approved on its build.
async fn approved(app: &Application, fifth: u8, sixth: u8) -> laravel::Result<(World, app::models::User)> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(app, "m1", "main", &["m0"], &[("web/home", boxes(0))]).await;
    for (pr, commit, branch, bits) in [(5, "a1", "feat-a", fifth), (6, "b1", "feat-b", sixth)] {
        let id = Box::pin(w.start(
            app,
            commit,
            branch,
            Some(("main", Some(pr))),
            &["m1", "m0"],
            &[("web/home", boxes(bits))],
            json!({}),
        ))
        .await;
        let b = Box::pin(w.finish(app, &id)).await;
        review_as(b, Some(ada.id), "approve", &[]).await?;
    }
    Ok((w, ada))
}

/// The group: 5's entry (started, never finished: it only has to exist) then 6's, built over `base` with `bits`.
async fn group(w: &World, app: &Application, base: &[&str], bits: u8) -> Build {
    let first = [&["q1"][..], base].concat();
    Box::pin(w.start(app, "q1", &queue(5), None, base, &[("web/home", boxes(1))], json!({}))).await;
    w.build(app, "q2", &queue(6), &first, &[("web/home", boxes(bits))]).await
}

#[laravel::test]
async fn a_queue_build_made_of_its_pull_requests_approved_changes_settles(app: Application) -> laravel::Result<()> {
    Box::pin(settles(app)).await
}

async fn settles(app: Application) -> laravel::Result<()> {
    // 5 adds a blue box top left, 6 a green one top right; the group shows both, which neither approved as a whole
    let (w, _) = approved(&app, 1, 2).await?;
    let q = group(&w, &app, &["m1", "m0"], 1 | 2).await;
    assert_eq!(q.review_state, "approved");
    let home = snapshot(&q, "web/home").await?;
    assert_eq!(home.review.as_deref(), Some("approved"));
    let composed = app::domain::composition::of_snapshot(&home).expect("settled by composition");
    assert_eq!(composed["prs"], json!([5, 6]));
    assert_eq!(composed["label"], "Settled: made of PR #5's and PR #6's approved changes");
    // The check says so, naming both
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let check = app::forge::checks::check_for(&q, &w.project, &org).await?;
    let line = "1 change settled by composition: each changed region is one PR #5 or PR #6 approved";
    assert!(check.summary.contains(line), "{}", check.summary);
    Ok(())
}

/// An entry that compares with an earlier entry of its group (approved, so its base) shows only the changes after it:
/// the earlier pull requests' changes are in the base, not asked for again.
#[laravel::test]
async fn an_entry_over_an_earlier_approved_entry_settles_its_own_part(app: Application) -> laravel::Result<()> {
    Box::pin(over_earlier(app)).await
}

async fn over_earlier(app: Application) -> laravel::Result<()> {
    let (w, _) = approved(&app, 1, 2).await?;
    let q1 = w.build(&app, "q1", &queue(5), &["m1", "m0"], &[("web/home", boxes(1))]).await;
    assert_eq!(q1.review_state, "approved", "carried from 5");
    let q2 = w.build(&app, "q2", &queue(6), &["q1", "m1", "m0"], &[("web/home", boxes(1 | 2))]).await;
    assert_eq!(q2.review_state, "approved");
    let composed = app::domain::composition::of_snapshot(&snapshot(&q2, "web/home").await?).expect("settled");
    assert_eq!(composed["prs"], json!([6]), "5's change is in the base");
    Ok(())
}

#[laravel::test]
async fn a_queue_build_with_anything_nobody_approved_waits(app: Application) -> laravel::Result<()> {
    Box::pin(waits(app)).await
}

async fn waits(app: Application) -> laravel::Result<()> {
    // A region neither pull request changed: the purple box
    let (w, _) = approved(&app, 1, 2).await?;
    let q = group(&w, &app, &["m1", "m0"], 1 | 2 | 32).await;
    assert_eq!(q.review_state, "pending", "a region nobody approved");
    assert!(app::domain::composition::of_snapshot(&snapshot(&q, "web/home").await?).is_none());

    // Half applied: 5 approved a blue box and a yellow one; the group shows only the blue one, beside 6's green box.
    // Every region shown is approved, but 5's change didn't land whole: a conflict, for a person
    let (w, _) = approved(&app, 1 | 4, 2).await?;
    let q = group(&w, &app, &["m1", "m0"], 1 | 2).await;
    assert_eq!(q.review_state, "pending", "half of 5's change");

    // Overlap: 5 and 6 both turned the middle box yellow; each is whole in the group, but two pull requests changed the
    // same place
    let (w, _) = approved(&app, 1 | 4, 4 | 2).await?;
    let q = group(&w, &app, &["m1", "m0"], 1 | 4 | 2).await;
    assert_eq!(q.review_state, "pending", "two pull requests changed the middle box");
    Ok(())
}

#[laravel::test]
async fn a_region_the_base_branch_changed_since_waits(app: Application) -> laravel::Result<()> {
    Box::pin(base_changed(app)).await
}

async fn base_changed(app: Application) -> laravel::Result<()> {
    let (w, ada) = approved(&app, 1, 2).await?;
    // Main turns the top left box red since; the group puts 5's blue over it: 5 approved blue over white, not over red
    let main = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", boxes(16))]).await;
    review_as(main, Some(ada.id), "approve", &[]).await?;
    let q = group(&w, &app, &["m2", "m1", "m0"], 1 | 2).await;
    assert_eq!(q.review_state, "pending");

    // A change main made elsewhere is in the base: main adds a purple box, and the group's two boxes still settle
    let (w, ada) = approved(&app, 1, 2).await?;
    let main = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", boxes(32))]).await;
    review_as(main, Some(ada.id), "approve", &[]).await?;
    let q = group(&w, &app, &["m2", "m1", "m0"], 1 | 2 | 32).await;
    assert_eq!(q.review_state, "approved", "main's purple box is in the base; the blue and green ones are 5's and 6's");
    Ok(())
}
