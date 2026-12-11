//! A pull request's screenshot that drifts past the threshold in steps each under it waits for review on the pull
//! request, not first in the merge queue (`domain::drift`); a reviewed change plus noise under the threshold still
//! passes.

use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{World, grey_box, review_as, reviewer, snapshot, world};

/// Main's home page with no box, its visualci.yml at threshold 0.1, as every build here has it (so the settings are no
/// change to review).
async fn main_build(app: &Application) -> laravel::Result<(World, app::models::Build)> {
    let w = world().await?;
    let id = Box::pin(w.start(app, "m1", "main", None, &["m0"], &[("web/home", grey_box(0))], threshold())).await;
    let main = Box::pin(w.finish(app, &id)).await;
    Ok((w, main))
}

fn threshold() -> serde_json::Value {
    json!({ "config": { "threshold": 0.1 } })
}

/// Pull request 5's build at `sha`, its home page's box `darker` levels under white.
async fn step(app: &Application, w: &World, sha: &str, parents: &[&str], darker: u8) -> app::models::Build {
    let at = Some(("main", Some(5)));
    let id = Box::pin(w.start(app, sha, "feat-a", at, parents, &[("web/home", grey_box(darker))], threshold())).await;
    Box::pin(w.finish(app, &id)).await
}

#[laravel::test]
async fn two_steps_under_the_threshold_that_add_up_over_it_wait_on_the_pull_request(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(add_up(app)).await
}

async fn add_up(app: Application) -> laravel::Result<()> {
    let (w, main) = main_build(&app).await?;
    // 20 levels darker: under 0.1 (a grey delta of about 200 of the 352 it allows), nothing to review
    let first = step(&app, &w, "a1", &["m1", "m0"], 20).await;
    assert_eq!(first.review_state, "auto_approved");
    // 20 more: under 0.1 from the first, but 40 from main's, which nobody reviewed: it waits, over main's version
    let second = step(&app, &w, "a2", &["a1", "m1", "m0"], 40).await;
    let home = snapshot(&second, "web/home").await?;
    assert_eq!((home.state.as_str(), second.review_state.as_str()), ("changed", "pending"));
    assert_eq!(home.base_snapshot_id, Some(snapshot(&main, "web/home").await?.id));
    // A third build back at 20 levels is the first's version again: under it, and under main's
    let third = step(&app, &w, "a3", &["a2", "a1", "m1", "m0"], 20).await;
    assert_eq!(third.review_state, "auto_approved");
    Ok(())
}

#[laravel::test]
async fn a_reviewed_change_plus_noise_under_the_threshold_passes(app: Application) -> laravel::Result<()> {
    Box::pin(reviewed_plus_noise(app)).await
}

async fn reviewed_plus_noise(app: Application) -> laravel::Result<()> {
    let (w, _) = main_build(&app).await?;
    let ada = reviewer(&w).await?;
    // 40 levels darker, reviewed and approved
    let first = step(&app, &w, "a1", &["m1", "m0"], 40).await;
    assert_eq!(snapshot(&first, "web/home").await?.state, "changed");
    review_as(first, Some(ada.id), "approve", &[]).await?;
    // 20 more is under 0.1 from what Ada approved: it passes, measured from her review, not main's version
    let second = step(&app, &w, "a2", &["a1", "m1", "m0"], 60).await;
    assert_eq!(snapshot(&second, "web/home").await?.state, "unchanged");
    assert_eq!(second.review_state, "auto_approved");
    // And 20 more again: from the reviewed version that's 40, over it, so it waits
    let third = step(&app, &w, "a3", &["a2", "a1", "m1", "m0"], 80).await;
    assert_eq!(
        (snapshot(&third, "web/home").await?.state.as_str(), third.review_state.as_str()),
        ("changed", "pending")
    );
    Ok(())
}
