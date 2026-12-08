//! A merged pull request's approval made over a version the default branch has since moved past (VisualCI main
//! journeys build #3247, 8 Dec 2026): #504 branched before #502 changed the first-run token page, approved its own
//! version over the old one, and its merge put main's baseline back to the page without #502's row.

use app::domain::baselines;
use app::models::Build;
use laravel::testing::prelude::*;

use super::{BLUE, GREEN, RED, World, states, world};

/// Main at m1 has the home page red. `other` turns it blue, is approved and merges at m2, and main's build there
/// agrees. `feature`, branched at m1, turned it green over the red page and was approved; it merges at s1 without a
/// rebase. Returns main's build at m2.
async fn merged_over_an_old_version(app: &Application, w: &World) -> laravel::Result<Build> {
    w.build(app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let f1 =
        w.build_into(app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    w.approve(f1).await;
    let o1 = w.build_into(app, "o1", "other", "main", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    w.approve(o1).await;
    baselines::record_merge(w.project.id, "other", "main", "m2", Some("o1")).await?;
    let m2 = w.build(app, "m2", "main", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    assert_eq!(m2.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&m2).await?);
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    Ok(m2)
}

/// The merge left the home page as main had it: main's build at s1 matches main's version, and the feature's old
/// approval doesn't take main back to green.
#[laravel::test]
async fn a_merged_approval_over_an_old_version_doesnt_take_main_back(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    Box::pin(merged_over_an_old_version(&app, &w)).await?;
    let s1 = w.build(&app, "s1", "main", &["m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    assert_eq!(s1.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&s1).await?);
    Ok(())
}

/// The merge did bring the feature's green page: nobody compared it with main's blue one, so it waits for review.
#[laravel::test]
async fn a_merged_approval_over_an_old_version_waits_for_review(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    Box::pin(merged_over_an_old_version(&app, &w)).await?;
    let s1 = w.build(&app, "s1", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(
        states(&s1).await?,
        vec![("web/about".into(), "unchanged".into()), ("web/home".into(), "changed".into())]
    );
    assert_eq!(s1.review_state, "pending");
    Ok(())
}
