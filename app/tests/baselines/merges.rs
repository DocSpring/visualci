//! A merged pull request's approvals that a rebase left behind, and pull request builds whose only changes the default
//! branch's review approved (DocSpring/visualci main build #1935, 6 Dec 2026).

use app::domain::{baselines, comments, inherited};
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

/// An older build of a branch approved after a newer one of the same branch was made: the newer build, whose only
/// change is that same new version, is approved with it (docspring/fleetlayer main #2863 after #2848, 9 Dec 2026). A
/// newer build with a change of its own still waits.
#[laravel::test]
async fn approving_an_older_build_settles_the_same_branchs_newer_build_with_its_change(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    let m3 = w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!((m2.review_state.as_str(), m3.review_state.as_str()), ("pending", "pending"));

    let m2 = w.approve(m2).await;
    assert_eq!(inherited::settle_on_approval(&m2).await?, vec![m3.id]);
    let m3 = app::models::Build::find_or_fail(m3.id).await?;
    assert_eq!(m3.review_state, "approved");
    let m4 = w.build(&app, "m4", "main", &["m3", "m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(m4.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&m4).await?);

    // A newer build with its own change too waits for it.
    let m5 =
        w.build(&app, "m5", "main", &["m4", "m3", "m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    let m6 = w
        .build(&app, "m6", "main", &["m5", "m4", "m3", "m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", GREEN)])
        .await;
    let m5 = w.approve(m5).await;
    assert!(inherited::settle_on_approval(&m5).await?.is_empty(), "m6 changed the about page too");
    let m6 = app::models::Build::find_or_fail(m6.id).await?;
    assert_eq!(m6.review_state, "pending");
    Ok(())
}

/// A review note open on the newer build's branch holds it (sc-11779): approving the older build leaves it pending, as
/// approving it by hand would be refused, until the note is resolved.
#[laravel::test]
async fn a_review_note_on_the_branch_keeps_its_newer_build_pending(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let m3 = w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    let m2 = w.approve(m2).await;
    let author = comments::Author { user_id: None, by_agent: true, agent: Some("reviewer".to_string()) };
    comments::start_on_build(&m3, &author, "Hold this one: the header moved").await?.expect("the note starts");

    assert!(inherited::settle_on_approval(&m2).await?.is_empty(), "the note holds m3");
    assert_eq!(app::models::Build::find_or_fail(m3.id).await?.review_state, "pending");
    comments::resolve_on_build(&m3, None, Some("reviewer")).await?;
    assert_eq!(inherited::settle_on_approval(&m2).await?, vec![m3.id], "only the note held it");
    Ok(())
}

/// A pull request build settled by main's approval holds `inherited` approvals of main's own change. When the pull
/// request merges after main changed that snapshot again, they aren't copied back: main's next build keeps main's newer
/// version.
#[laravel::test]
async fn a_merge_never_copies_back_what_main_approved_for_it(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    let f1 = w
        .build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)])
        .await;
    let m2 = w.approve(m2).await;
    assert_eq!(inherited::settle_on_approval(&m2).await?, vec![f1.id]);
    let m3 = w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    w.approve(m3).await;

    // Merged without a rebase: its head is f1.
    assert_eq!(baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?, 0);
    let m4 =
        w.build(&app, "m4", "main", &["s1", "m3", "m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    assert_eq!(m4.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&m4).await?);
    Ok(())
}

/// Rejecting main's build after its approval settled a pull request build withdraws that: the pull request build waits
/// for review again.
#[laravel::test]
async fn rejecting_main_after_it_settled_a_pull_request_build_unsettles_it(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    let f1 = w
        .build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)])
        .await;
    let m2 = w.approve(m2).await;
    assert_eq!(inherited::settle_on_approval(&m2).await?, vec![f1.id]);

    let via = app::domain::reviews::Via::default();
    let m2 = Box::pin(app::domain::reviews::review(m2, None, &via, "reject", None, None)).await?.unwrap();
    assert_eq!(m2.review_state, "rejected");
    assert_eq!(inherited::unsettle_on_rejection(&m2).await?, vec![f1.id]);
    let f1 = app::models::Build::find_or_fail(f1.id).await?;
    assert_eq!(f1.review_state, "pending");
    let fid = f1.id;
    let left: Option<i64> =
        laravel::db::query!("SELECT count(*) FROM baselines WHERE build_id = {fid}").scalar().await?;
    assert_eq!(left, Some(0));
    Ok(())
}

/// Someone approved the settled pull request build's change there too: rejecting main's build afterwards leaves that
/// approval alone.
#[laravel::test]
async fn a_change_approved_on_the_pull_request_too_stays_approved_when_main_is_rejected(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    let f1 = w
        .build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)])
        .await;
    let m2 = w.approve(m2).await;
    assert_eq!(inherited::settle_on_approval(&m2).await?, vec![f1.id]);
    let f1 = w.approve(app::models::Build::find_or_fail(f1.id).await?).await;

    let via = app::domain::reviews::Via::default();
    let m2 = Box::pin(app::domain::reviews::review(m2, None, &via, "reject", None, None)).await?.unwrap();
    assert!(inherited::unsettle_on_rejection(&m2).await?.is_empty());
    assert_eq!(app::models::Build::find_or_fail(f1.id).await?.review_state, "approved");
    Ok(())
}

/// A settled removal (main dropped a snapshot, the pull request build inherited that) is withdrawn too when main's
/// build is rejected: the pull request build waits for its review again.
#[laravel::test]
async fn rejecting_main_unsettles_an_inherited_removal(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED)]).await;
    assert_eq!(f1.review_state, "pending", "{:?}", states(&f1).await?);
    let m2 = w.approve(m2).await;
    assert_eq!(inherited::settle_on_approval(&m2).await?, vec![f1.id]);

    let via = app::domain::reviews::Via::default();
    let m2 = Box::pin(app::domain::reviews::review(m2, None, &via, "reject", None, None)).await?.unwrap();
    assert_eq!(inherited::unsettle_on_rejection(&m2).await?, vec![f1.id]);
    let about = super::row(&app::models::Build::find_or_fail(f1.id).await?, "web/about").await;
    assert_eq!((about.state.as_str(), about.review.as_deref()), ("removed", None));
    Ok(())
}

/// The pull request's change was approved, then it rebased onto a newer main build (main changed another snapshot):
/// its later builds compare that snapshot with main's version, list it as changed and carry the pull request's own
/// approval (the same change over the same base). Merging copies that approval, so main's next build has nothing to
/// review (DocSpring/visualci main builds #2105 and #2108 after PR #353, 6 Dec 2026).
#[laravel::test]
async fn a_merge_copies_an_approval_its_later_builds_matched(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let f1 =
        w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    w.approve(f1).await;

    // Main moves on elsewhere, and the feature rebases onto it.
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", BLUE)]).await;
    w.approve(m2).await;
    let f2 = w
        .build_into(&app, "f2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", BLUE)])
        .await;
    assert_eq!(f2.conclusion.as_deref(), Some("changes"), "{:?}", states(&f2).await?);
    assert_eq!(f2.review_state, "approved", "the approval carries");

    let copied = baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    assert_eq!(copied, 1, "f1's approval of the home page is copied");
    let m3 = w.build(&app, "m3", "main", &["s1", "m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", BLUE)]).await;
    assert_eq!(m3.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&m3).await?);
    Ok(())
}

/// The pull request's change was approved, then main changed the same snapshot and the pull request rebased but kept
/// its own version: nobody compared that version with main's newer one, so its later builds wait for that review, the
/// approval isn't copied, and main's next build waits for it too.
#[laravel::test]
async fn a_merge_never_copies_an_approval_made_over_a_base_main_has_since_changed(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let f1 =
        w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    w.approve(f1).await;

    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    w.approve(m2).await;
    let f2 = w
        .build_into(&app, "f2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)])
        .await;
    assert_eq!(f2.conclusion.as_deref(), Some("changes"), "{:?}", states(&f2).await?);
    assert_eq!(f2.review_state, "pending", "approved over red, not over main's blue");

    let copied = baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    assert_eq!(copied, 0, "f1 approved green over red, not over main's blue");
    let m3 = w.build(&app, "m3", "main", &["s1", "m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(m3.review_state, "pending", "{:?}", states(&m3).await?);
    Ok(())
}
