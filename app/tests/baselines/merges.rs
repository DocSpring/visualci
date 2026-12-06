//! A merged pull request's approvals that a rebase left behind, and pull request builds whose only changes the default
//! branch's review approved (DocSpring/visualci main build #1935, 6 Dec 2026).

use app::domain::{baselines, inherited};
use laravel::testing::prelude::*;

use super::{BLUE, GREEN, RED, states, world};

/// The pull request's change was approved, then main changed the same snapshot and the pull request rebased onto it:
/// its later builds match main's newer version (unchanged), so its old approval is stale. Merging must not copy it to
/// main, or main's next build compares with the pull request's old version and waits for a review of nothing.
#[laravel::test]
async fn a_merge_never_copies_an_approval_that_a_rebase_left_behind(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let f1 =
        w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    w.approve(f1).await;

    // Main moves on: another pull request changed the home page again, approved there.
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    w.approve(m2).await;
    // Rebased onto m2, the feature has main's version of the home page: nothing of its own changed there.
    let f2 = w
        .build_into(&app, "f2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)])
        .await;
    assert_eq!(f2.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&f2).await?);

    let copied = baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    assert_eq!(copied, 0, "the stale approval of f1 isn't copied");
    let m3 = w.build(&app, "m3", "main", &["s1", "m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    assert_eq!(m3.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&m3).await?);
    Ok(())
}

/// Approving main's build settles the pull request builds made on top of it whose only changes were its changes; a
/// pull request build with a change of its own still waits.
#[laravel::test]
async fn approving_main_settles_pull_request_builds_that_only_inherited_its_changes(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(m2.review_state, "pending");
    let only = w
        .build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)])
        .await;
    let own = w
        .build_into(&app, "g1", "other", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", BLUE)])
        .await;
    assert_eq!((only.review_state.as_str(), own.review_state.as_str()), ("pending", "pending"));

    let m2 = w.approve(m2).await;
    let settled = inherited::settle_on_approval(&m2).await?;
    assert_eq!(settled, vec![only.id]);
    let only = app::models::Build::find_or_fail(only.id).await?;
    assert_eq!(only.review_state, "approved");
    let own = app::models::Build::find_or_fail(own.id).await?;
    assert_eq!(own.review_state, "pending", "its own change still waits");
    assert!(inherited::settle_on_approval(&m2).await?.is_empty(), "settled once");

    // The feature's next build compares with main's approved build: nothing to review.
    let f2 = w
        .build_into(
            &app,
            "f2",
            "feature",
            "main",
            &["f1", "m2", "m1", "m0"],
            &[("web/home", GREEN), ("web/about", RED)],
        )
        .await;
    assert_eq!(f2.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&f2).await?);
    Ok(())
}
