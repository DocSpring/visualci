//! A pull request's rebuild after an approval still lists what the pull request changes: the page stays changed and
//! the approval carries (`carried_approvals`), rather than passing as "approved before" and dropping out of the
//! pull request's check and comment.

use laravel::testing::prelude::*;

use crate::baselines::{GREEN, RED, review_as, reviewer, snapshot, world};

const BLUE: [u8; 3] = [0, 0, 255];

#[laravel::test]
async fn a_rebuild_after_an_approval_still_lists_the_change(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", BLUE)]).await;
    let p1_number = p1.number;
    review_as(p1, Some(ada.id), "approve", &[]).await?;

    // The same change built again (a rerun, or a commit that touches something else)
    let p2 = w.build_into(&app, "p2", "feature", "main", &["p1", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&p2, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", Some("approved")));
    assert_eq!(p2.review_state, "approved");
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let check = app::forge::checks::check_for(&p2, &w.project, &org).await?;
    assert_eq!(check.conclusion.as_deref(), Some("success"));
    let line = format!("1 change approved earlier on this branch by Ada (build #{p1_number}).");
    assert!(check.summary.contains(&line), "{}", check.summary);
    Ok(())
}

/// The change was approved against another main: once main changes the same screen, the rebased pull request's same
/// image is a change over a new base, and waits for review again.
#[laravel::test]
async fn a_rebase_onto_a_main_that_changed_the_screen_asks_again(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", BLUE)]).await;
    review_as(p1, Some(ada.id), "approve", &[]).await?;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;

    let p2 = w.build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&p2, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None));
    assert_eq!(p2.review_state, "pending");
    Ok(())
}
