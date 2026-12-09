//! A pull request's changeset (`domain::changeset`) is what the pull request changes against its base branch as the
//! base branch is where the pull request's newest build forked from it (sc-10572). Main moving on and the pull request
//! taking main's changes in, by merging main or by rebasing onto it, adds nothing to the pull request's changes.

use app::domain::changeset::{Suite, Target, changeset};
use laravel::testing::prelude::*;
use serde_json::json;

use super::{BLUE, GREEN, RED, World, states, world};

/// Each entry as "name change review".
fn entries(suites: &[Suite]) -> Vec<String> {
    suites[0].entries.iter().map(|e| format!("{} {} {}", e.name, e.change, e.review)).collect()
}

async fn changes(w: &World) -> laravel::Result<Vec<String>> {
    Ok(entries(&changeset(&w.project, &Target::Pr(1)).await?))
}

/// The pull request forks from m1 and changes the about page; main then changes the home page, approved there, and the
/// pull request merges main in. The home page is main's change, not the pull request's.
#[laravel::test]
async fn main_merged_into_a_pull_request_isnt_the_pull_requests_change(app: Application) -> laravel::Result<()> {
    Box::pin(merged_main(app)).await
}

async fn merged_main(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", GREEN)]).await;
    assert_eq!(changes(&w).await?, ["web/about changed pending"]);

    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    let m2_number = m2.number;
    w.approve(m2).await;
    // The merge commit f2 has both lines in its history.
    let f2 = w
        .build_into(
            &app,
            "f2",
            "feature",
            "main",
            &["f1", "m2", "m1", "m0"],
            &[("web/home", BLUE), ("web/about", GREEN)],
        )
        .await;
    assert_eq!(f2.conclusion.as_deref(), Some("changes"), "{:?}", states(&f2).await?);
    assert_eq!(changes(&w).await?, ["web/about changed pending"]);
    let suites = changeset(&w.project, &Target::Pr(1)).await?;
    assert_eq!((suites[0].head_build, suites[0].base_build), (f2.number, Some(m2_number)), "against main's m2");
    Ok(())
}

/// The same, rebased: the pull request's commits are made again on top of m2, so its first build's commit isn't in
/// the newest build's history at all.
#[laravel::test]
async fn a_pull_request_rebased_onto_main_has_only_its_own_changes(app: Application) -> laravel::Result<()> {
    Box::pin(rebased(app)).await
}

async fn rebased(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", GREEN)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    w.approve(m2).await;
    let g1 = w
        .build_into(&app, "g1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", GREEN)])
        .await;
    assert_eq!(changes(&w).await?, ["web/about changed pending"]);

    // Approved in the pull request, it stays the pull request's change.
    w.approve(g1).await;
    assert_eq!(changes(&w).await?, ["web/about changed approved"]);
    Ok(())
}

/// Another branch merged into the pull request is the pull request's change too, approved there or not: merging the
/// pull request brings it to main. Only main's builds and approvals are the base.
#[laravel::test]
async fn another_branch_merged_into_a_pull_request_is_its_change(app: Application) -> laravel::Result<()> {
    Box::pin(merged_other(app)).await
}

async fn merged_other(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", GREEN)]).await;
    let o1 = w.build(&app, "o1", "other", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    w.approve(o1).await;
    w.build_into(&app, "f2", "feature", "main", &["f1", "o1", "m1", "m0"], &[("web/home", BLUE), ("web/about", GREEN)])
        .await;
    assert_eq!(changes(&w).await?, ["web/about changed pending", "web/home changed approved"]);
    Ok(())
}

/// A build still receiving has no snapshots yet, and one that received nothing failed as a whole: neither makes every
/// base snapshot removed (a Fleetlayer job that sent nothing read "16 removed", sc-9177). The changeset stays as of
/// the last build that finished comparing, and with none finished it has no entries.
#[laravel::test]
async fn a_build_that_hasnt_received_anything_removes_nothing(app: Application) -> laravel::Result<()> {
    Box::pin(nothing_received(app)).await
}

async fn nothing_received(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let pr = Some(("main", Some(1)));
    // The pull request's first build is still receiving: nothing finished, nothing removed
    Box::pin(w.start(&app, "f1", "feature", pr, &["m1", "m0"], &[], json!({}))).await;
    let suites = changeset(&w.project, &Target::Pr(1)).await?;
    assert!(!suites[0].finished);
    assert!(suites[0].entries.is_empty(), "{:?}", entries(&suites));

    let f2 =
        w.build_into(&app, "f2", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", GREEN)]).await;
    assert_eq!(changes(&w).await?, ["web/about changed pending"]);
    // The next build is still receiving: the changeset stays as of f2
    Box::pin(w.start(&app, "f3", "feature", pr, &["f2", "m1", "m0"], &[], json!({}))).await;
    let suites = changeset(&w.project, &Target::Pr(1)).await?;
    assert_eq!(entries(&suites), ["web/about changed pending"]);
    assert_eq!((suites[0].head_build, suites[0].finished), (f2.number, true));
    // CI finalizes it with nothing (an empty build: its base's snapshots recorded removed): still as of f2
    let auth = format!("Bearer {}", w.token);
    let f3: app::models::Build =
        app::models::Build::query().filter(app::models::Build::commit_sha.eq("f3")).first().await?.expect("f3");
    app.post(format!("/api/v1/builds/{}/finalize", f3.pid)).header("authorization", &auth).await;
    let f3 = app::models::Build::find_or_fail(f3.id).await?;
    assert!(app::domain::changeset::received_nothing(&f3), "{:?} {:?}", f3.conclusion, f3.error);
    let suites = changeset(&w.project, &Target::Pr(1)).await?;
    assert_eq!(entries(&suites), ["web/about changed pending"]);
    assert_eq!(suites[0].head_build, f2.number);
    Ok(())
}
