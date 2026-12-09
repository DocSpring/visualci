//! A pull request build's changes its base branch already has (`domain::on_main`): counted apart, with a line on the
//! build page and the check, and gone after a rebase. And a pull request build waits while its base branch's build of
//! a commit in its history is still processing, so it isn't compared with an older one (build #3757, 9 Dec 2026).

use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{GREEN, RED, review_as, reviewer, snapshot, world};

const BLUE: [u8; 3] = [0, 0, 255];

/// Main red at `m1`; pull request 6 turns `changed` green, approved on its build, and merges as `m2`, whose build is
/// main's newest: what a pull request still based on `m1` hasn't got.
async fn main_moved_on(
    app: &Application,
    changed: &[&str],
) -> laravel::Result<(crate::baselines::World, app::models::Build)> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    let names = ["web/home", "web/about"];
    let at = |green: &[&str]| -> Vec<(&'static str, [u8; 3])> {
        names.iter().map(|n| (*n, if green.contains(n) { GREEN } else { RED })).collect()
    };
    w.build(app, "m1", "main", &["m0"], &at(&[])).await;
    let id =
        Box::pin(w.start(app, "b1", "feat-b", Some(("main", Some(6))), &["m1", "m0"], &at(changed), json!({}))).await;
    let theirs = Box::pin(w.finish(app, &id)).await;
    review_as(theirs, Some(ada.id), "approve", &[]).await?;
    app::domain::baselines::record_merge(w.project.id, "feat-b", "main", "m2", Some("b1")).await?;
    let m2 = w.build(app, "m2", "main", &["b1", "m1", "m0"], &at(changed)).await;
    assert_eq!(m2.review_state, "auto_approved", "main's build of the merge");
    Ok((w, m2))
}

#[laravel::test]
async fn changes_main_already_has_are_counted_apart(app: Application) -> laravel::Result<()> {
    Box::pin(counted_apart(app)).await
}

async fn counted_apart(app: Application) -> laravel::Result<()> {
    let (w, m2) = main_moved_on(&app, &["web/home"]).await?;
    // Pull request 7, merged with main's change but based on m1, turns the about page blue
    let pr = w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", BLUE)]).await;
    let (home, about) = (snapshot(&pr, "web/home").await?, snapshot(&pr, "web/about").await?);
    assert_eq!((home.state.as_str(), about.state.as_str()), ("changed", "changed"));
    let found = app::domain::on_main::of_build(&pr).await?;
    assert_eq!(found.len(), 1, "{found:?}");
    let on = &found[&home.id];
    assert_eq!((on.branch.as_str(), on.build), ("main", m2.number));
    assert_eq!(on.label(), format!("Already on main (build #{}): rebase to drop it", m2.number));
    let line = format!("1 of these changes is already on main (build #{}): rebase to drop it.", m2.number);
    assert_eq!(app::domain::on_main::summary(&pr).await?, Some(line.clone()));
    // The check says so
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let check = app::forge::checks::check_for(&pr, &w.project, &org).await?;
    assert!(check.summary.contains(&line), "{}", check.summary);

    // After a rebase onto m2 only the pull request's own change is left, and no line
    let rebased = w
        .build_into(&app, "p2", "feat", "main", &["m2", "b1", "m1", "m0"], &[("web/home", GREEN), ("web/about", BLUE)])
        .await;
    assert_eq!(snapshot(&rebased, "web/home").await?.state, "unchanged");
    assert!(app::domain::on_main::of_build(&rebased).await?.is_empty());
    assert_eq!(app::domain::on_main::summary(&rebased).await?, None);
    // Main's own builds have none
    assert!(app::domain::on_main::of_build(&m2).await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn every_change_already_on_main_says_these(app: Application) -> laravel::Result<()> {
    let (w, m2) = main_moved_on(&app, &["web/home", "web/about"]).await?;
    let pr =
        Box::pin(w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", GREEN)]))
            .await;
    let line = format!("These 2 changes are already on main (build #{}): rebase to drop them.", m2.number);
    assert_eq!(app::domain::on_main::summary(&pr).await?, Some(line));
    Ok(())
}

#[laravel::test]
async fn a_pull_request_build_waits_for_main_s_build_of_its_base(app: Application) -> laravel::Result<()> {
    Box::pin(waits(app)).await
}

async fn waits(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let m2 = review_as(m2, Some(ada.id), "approve", &[]).await?;
    // Main's build of m2 still processing (as #563's was)
    let main_id = m2.id;
    db::query!("UPDATE builds SET state = 'processing' WHERE id = {main_id}").update().await?;
    // The pull request based on m2 doesn't compare with m1's build meanwhile
    let id = Box::pin(w.start(
        &app,
        "p1",
        "feat",
        Some(("main", Some(7))),
        &["m2", "m1", "m0"],
        &[("web/home", GREEN)],
        json!({}),
    ))
    .await;
    let auth = format!("Bearer {}", w.token);
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    assert_eq!(done.json()["state"], "processing", "{}", done.text());
    // Main's build finishes: the pull request's is compared with it, and its home page didn't change
    db::query!("UPDATE builds SET state = 'completed' WHERE id = {main_id}").update().await?;
    let pr = app::models::Build::query()
        .filter(app::models::Build::pid.eq(id.parse::<laravel::str::Uuid>()?))
        .first()
        .await?
        .expect("the build");
    app::jobs::process_build::ProcessBuild { build_id: pr.id }.dispatch().await?;
    let pr = app::models::Build::find_or_fail(pr.id).await?;
    assert_eq!(pr.state, "completed");
    assert_eq!(pr.base_build_id, Some(m2.id));
    assert_eq!(snapshot(&pr, "web/home").await?.state, "unchanged");
    Ok(())
}

#[laravel::test]
async fn a_pull_request_build_stops_waiting_after_an_hour(app: Application) -> laravel::Result<()> {
    Box::pin(stops_waiting(app)).await
}

async fn stops_waiting(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let main_id = m2.id;
    db::query!("UPDATE builds SET state = 'processing' WHERE id = {main_id}").update().await?;
    let id = Box::pin(w.start(
        &app,
        "p1",
        "feat",
        Some(("main", Some(7))),
        &["m2", "m1", "m0"],
        &[("web/home", GREEN)],
        json!({}),
    ))
    .await;
    let auth = format!("Bearer {}", w.token);
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    assert_eq!(done.json()["state"], "processing", "{}", done.text());
    // An hour on, main's build still processing: it compares with the approved build it has, and names it
    let pr = app::models::Build::query()
        .filter(app::models::Build::pid.eq(id.parse::<laravel::str::Uuid>()?))
        .first()
        .await?
        .expect("the build");
    let pr_id = pr.id;
    db::query!("UPDATE builds SET finalized_at = now() - interval '61 minutes' WHERE id = {pr_id}").update().await?;
    app::jobs::process_build::ProcessBuild { build_id: pr_id }.dispatch().await?;
    let pr = app::models::Build::find_or_fail(pr_id).await?;
    assert_eq!(pr.state, "completed");
    assert_eq!(pr.base_build_id, Some(m1.id));
    assert_eq!(snapshot(&pr, "web/home").await?.state, "changed");
    Ok(())
}
