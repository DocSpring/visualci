//! A pull request build's changes its base branch already has (`domain::on_main`): counted apart, approved as main's,
//! with a line on the build page and the check, and gone after a rebase. And a pull request build waits while its base branch's build of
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
) -> laravel::Result<(crate::baselines::World, app::models::Build, i64)> {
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
    Ok((w, m2, ada.id))
}

#[laravel::test]
async fn changes_main_already_has_are_counted_apart(app: Application) -> laravel::Result<()> {
    Box::pin(counted_apart(app)).await
}

async fn counted_apart(app: Application) -> laravel::Result<()> {
    let (w, m2, _) = main_moved_on(&app, &["web/home"]).await?;
    // Pull request 7, merged with main's change but based on m1, turns the about page blue
    let pr = w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", BLUE)]).await;
    let (home, about) = (snapshot(&pr, "web/home").await?, snapshot(&pr, "web/about").await?);
    assert_eq!((home.state.as_str(), about.state.as_str()), ("changed", "changed"));
    let found = app::domain::on_main::of_build(&pr).await?;
    assert_eq!(found.len(), 1, "{found:?}");
    let on = &found[&home.id];
    assert_eq!((on.branch.as_str(), on.build), ("main", m2.number));
    assert_eq!(on.label(), format!("Already on main (build #{})", m2.number));
    // Main's change is approved as main's; the pull request's own waits for review
    assert_eq!(snapshot(&pr, "web/home").await?.review.as_deref(), Some("approved"));
    assert_eq!(snapshot(&pr, "web/about").await?.review, None);
    assert_eq!(pr.review_state, "pending");
    let line = format!("1 of these changes is already on main (build #{}), approved there.", m2.number);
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
    let (w, m2, _) = main_moved_on(&app, &["web/home", "web/about"]).await?;
    let pr =
        Box::pin(w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", GREEN)]))
            .await;
    let line = format!("These 2 changes are already on main (build #{}), approved there.", m2.number);
    assert_eq!(app::domain::on_main::summary(&pr).await?, Some(line));
    // Nothing of its own: it concludes approved, with nobody's review (#667's builds 4477 and 4492, 9 Dec 2026)
    assert_eq!(pr.review_state, "approved");
    Ok(())
}

/// Settling again once every change main has is approved (or comes from another build) finds nothing to look up: an
/// empty name list failed build 14294's processing (`name IN ()`, VISUALCI-PROD-SERVER-N, 10 Dec 2026).
#[laravel::test]
async fn settling_with_every_change_already_reviewed_settles_nothing(app: Application) -> laravel::Result<()> {
    let (w, _, _) = main_moved_on(&app, &["web/home", "web/about"]).await?;
    let pr =
        Box::pin(w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", GREEN)]))
            .await;
    assert_eq!(snapshot(&pr, "web/home").await?.review.as_deref(), Some("approved"));
    assert_eq!(app::domain::on_main::settle(&pr).await?, 0);
    Ok(())
}

/// A change main already has waits for review under an open comment thread on the branch (a review couldn't approve it
/// either), and the line still says to rebase.
#[laravel::test]
async fn a_change_already_on_main_under_an_open_thread_waits(app: Application) -> laravel::Result<()> {
    let (w, m2, _) = main_moved_on(&app, &["web/home"]).await?;
    let first = w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let (project_id, pid, build_id) = (w.project.id, laravel::str::uuid7(), first.id);
    db::query!(
        "INSERT INTO comment_threads (pid, project_id, branch, snapshot_name, build_id) \
         VALUES ({pid}, {project_id}, 'feat', 'web/home', {build_id})"
    )
    .insert()
    .await?;
    let pr =
        w.build_into(&app, "p2", "feat", "main", &["p1", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(snapshot(&pr, "web/home").await?.review, None, "the thread needs an answer first");
    assert_eq!(pr.review_state, "pending");
    let line = format!("This change is already on main (build #{}): rebase to drop it.", m2.number);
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
    let pr_id = waiting_pr(&app, &w).await?;
    // Main's build finishes: the pull request's is compared with it, and its home page didn't change
    db::query!("UPDATE builds SET state = 'completed' WHERE id = {main_id}").update().await?;
    app::jobs::process_build::ProcessBuild { build_id: pr_id }.dispatch().await?;
    let pr = app::models::Build::find_or_fail(pr_id).await?;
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
    let pr_id = waiting_pr(&app, &w).await?;
    // An hour on, main's build still processing: it compares with the approved build it has, and names it
    db::query!("UPDATE builds SET finalized_at = now() - interval '61 minutes' WHERE id = {pr_id}").update().await?;
    app::jobs::process_build::ProcessBuild { build_id: pr_id }.dispatch().await?;
    let pr = app::models::Build::find_or_fail(pr_id).await?;
    assert_eq!(pr.state, "completed");
    assert_eq!(pr.base_build_id, Some(m1.id));
    assert_eq!(snapshot(&pr, "web/home").await?.state, "changed");
    Ok(())
}

/// What the review of #575 found: none of these is a change main already had.
#[laravel::test]
async fn a_merged_pull_requests_own_build_a_revert_and_a_queue_build_arent_counted(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(not_counted(app)).await
}

async fn not_counted(app: Application) -> laravel::Result<()> {
    let (w, m2, ada) = main_moved_on(&app, &["web/home"]).await?;
    // #6's own build, which merged as m2: main's build of its merge is newer and has its versions, but isn't older
    let theirs =
        app::models::Build::query().filter(app::models::Build::branch.eq("feat-b")).first().await?.expect("#6's build");
    assert!(app::domain::on_main::of_build(&theirs).await?.is_empty());

    // A pull request based on m2 turns the about page blue (approved), then back to red: the revert is its own
    let blue = w
        .build_into(
            &app,
            "r1",
            "revert",
            "main",
            &["m2", "b1", "m1", "m0"],
            &[("web/home", GREEN), ("web/about", BLUE)],
        )
        .await;
    review_as(blue, Some(ada), "approve", &[]).await?;
    let back = w
        .build_into(
            &app,
            "r2",
            "revert",
            "main",
            &["r1", "m2", "b1", "m1", "m0"],
            &[("web/home", GREEN), ("web/about", RED)],
        )
        .await;
    // Back to main's own version: nothing to count, whatever the comparison made of it
    assert!(app::domain::on_main::of_build(&back).await?.is_empty());

    // A merge queue build over m1 showing main's change can't be rebased: no line
    let queue = format!("gh-readonly-queue/main/pr-9-{}", "c".repeat(40));
    let q = w.build(&app, "q1", &queue, &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(snapshot(&q, "web/home").await?.state, "changed");
    assert!(app::domain::on_main::of_build(&q).await?.is_empty());
    assert_eq!(m2.branch, "main");
    Ok(())
}

#[laravel::test]
async fn a_pull_request_build_waits_for_main_s_build_still_coming_in(app: Application) -> laravel::Result<()> {
    Box::pin(waits_for_upload(app)).await
}

async fn waits_for_upload(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    // Main's build of m2 created, still uploading (unchanged, so it's approved on its own and becomes the anchor)
    let main_id = Box::pin(w.start(&app, "m2", "main", None, &["m1", "m0"], &[("web/home", RED)], json!({}))).await;
    let pr_id = waiting_pr(&app, &w).await?;
    // Main's build finishes, which runs the waiting one again: compared with m2's
    let m2 = Box::pin(w.finish(&app, &main_id)).await;
    let pr = app::models::Build::find_or_fail(pr_id).await?;
    assert_eq!(pr.state, "completed");
    assert_eq!(pr.base_build_id, Some(m2.id));
    Ok(())
}

/// A pull request build waiting for main's build is expected, however long main's CI takes: `/status` counts it apart
/// from the builds being processed (so a slow main never pages anyone as a stuck build), and its check says what it
/// waits for. Pull request builds that sent nothing waited 13 minutes for main's #2668 on 9 Dec 2026 and counted in
/// `oldest_processing_seconds`.
#[laravel::test]
async fn a_build_waiting_for_main_s_build_counts_apart_and_says_so(app: Application) -> laravel::Result<()> {
    Box::pin(waiting_counts_apart(app)).await
}

async fn waiting_counts_apart(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    // Main's build of m2 started receiving 20 minutes ago and is still uploading
    let main_pid = Box::pin(w.start(&app, "m2", "main", None, &["m1", "m0"], &[("web/home", RED)], json!({}))).await;
    let pid: laravel::str::Uuid = main_pid.parse()?;
    let main =
        app::models::Build::query().filter(app::models::Build::pid.eq(pid)).first().await?.expect("main's build");
    let main_id = main.id;
    db::query!("UPDATE builds SET created_at = now() - interval '20 minutes' WHERE id = {main_id}").update().await?;
    let pr_id = waiting_pr(&app, &w).await?;
    db::query!("UPDATE builds SET finalized_at = now() - interval '15 minutes' WHERE id = {pr_id}").update().await?;
    let pr = app::models::Build::find_or_fail(pr_id).await?;
    assert_eq!((pr.state.as_str(), pr.waiting_for_build_id), ("processing", Some(main_id)));

    let status = app.get("/status").await.json().clone();
    assert_eq!(status["builds_waiting_for_base"], 1, "{status}");
    let waited = status["oldest_waiting_for_base_seconds"].as_i64().unwrap();
    assert!((15 * 60..20 * 60).contains(&waited), "since its own finalize, not main's start: {status}");
    assert_eq!(status["builds_processing"], 0, "not counted as processing: {status}");
    assert_eq!(status["oldest_processing_seconds"], 0, "{status}");

    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let check = app::forge::checks::check_for(&pr, &w.project, &org).await?;
    assert_eq!(check.title, format!("Waiting for main's build #{}", main.number));
    assert!(check.summary.starts_with(&format!("main's build #{} of this suite", main.number)), "{}", check.summary);

    // Main's build completes before the waiting one has run again: it counts as processing again, from main's
    // finishing (a second ago), not its 15 minutes since finalize
    db::query!("UPDATE builds SET state = 'completed', completed_at = now() WHERE id = {main_id}").update().await?;
    let status = app.get("/status").await.json().clone();
    assert_eq!((status["builds_waiting_for_base"].clone(), status["builds_processing"].clone()), (json!(0), json!(1)));
    assert!(status["oldest_processing_seconds"].as_i64().unwrap() < 60, "from main's finishing: {status}");
    db::query!("UPDATE builds SET state = 'receiving', completed_at = NULL WHERE id = {main_id}").update().await?;

    // Main's build finishes, which runs the waiting one: done, and counted nowhere
    Box::pin(w.finish(&app, &main_pid)).await;
    let pr = app::models::Build::find_or_fail(pr_id).await?;
    assert_eq!((pr.state.as_str(), pr.waiting_for_build_id), ("completed", None));
    let waited: Option<bool> =
        db::query!("SELECT waited_until IS NOT NULL FROM builds WHERE id = {pr_id}").scalar().await?;
    assert_eq!(waited, Some(true), "when it stopped waiting");
    let status = app.get("/status").await.json().clone();
    assert_eq!((status["builds_waiting_for_base"].clone(), status["builds_processing"].clone()), (json!(0), json!(0)));
    assert_ne!(app::forge::checks::check_for(&pr, &w.project, &org).await?.title, check.title);
    Ok(())
}

/// Pull request 7's build at `p1`, over main's `m2`, finalized while main's build of `m2` hasn't finished: it waits.
async fn waiting_pr(app: &Application, w: &crate::baselines::World) -> laravel::Result<i64> {
    let at = Some(("main", Some(7)));
    let id = Box::pin(w.start(app, "p1", "feat", at, &["m2", "m1", "m0"], &[("web/home", GREEN)], json!({}))).await;
    let auth = format!("Bearer {}", w.token);
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    assert_eq!(done.json()["state"], "processing", "{}", done.text());
    let pid: laravel::str::Uuid = id.parse()?;
    Ok(app::models::Build::query().filter(app::models::Build::pid.eq(pid)).first().await?.expect("the build").id)
}

/// Main's version of a snapshot a merged pull request changed is its merge queue build's (`record_merge`), so a pull
/// request based there compares with the queue build: a change and a removal main has made since are counted all the
/// same. Build #3903's 8 settings changes were compared with #575's queue build, and only its 8 added snapshots were
/// counted (9 Dec 2026).
#[laravel::test]
async fn changes_and_removals_over_a_queue_build_s_version_are_counted(app: Application) -> laravel::Result<()> {
    Box::pin(over_queue_build(app)).await
}

async fn over_queue_build(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    // Pull request 6 turns both pages green in the queue, approved there, and merges as m2
    let queue = format!("gh-readonly-queue/main/pr-6-{}", "a".repeat(40));
    let q1 = w.build(&app, "q1", &queue, &["m1", "m0"], &[("web/home", GREEN), ("web/about", GREEN)]).await;
    review_as(q1, Some(ada.id), "approve", &[]).await?;
    app::domain::baselines::record_merge(w.project.id, &queue, "main", "m2", Some("q1")).await?;
    w.build(&app, "m2", "main", &["q1", "m1", "m0"], &[("web/home", GREEN), ("web/about", GREEN)]).await;
    // Pull request 8 then turns home blue and removes about, through the queue too, and merges as m3
    let queue8 = format!("gh-readonly-queue/main/pr-8-{}", "b".repeat(40));
    let q2 = w.build(&app, "q2", &queue8, &["m2", "q1", "m1", "m0"], &[("web/home", BLUE)]).await;
    review_as(q2, Some(ada.id), "approve", &[]).await?;
    app::domain::baselines::record_merge(w.project.id, &queue8, "main", "m3", Some("q2")).await?;
    let m3 = w.build(&app, "m3", "main", &["q2", "m2", "q1", "m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(m3.review_state, "auto_approved", "main's build of the merge");

    // Pull request 7, based on m2, has main's both changes: compared with the queue build's versions
    let pr = w.build_into(&app, "p1", "feat", "main", &["m2", "q1", "m1", "m0"], &[("web/home", BLUE)]).await;
    let (home, about) = (snapshot(&pr, "web/home").await?, snapshot(&pr, "web/about").await?);
    assert_eq!((home.state.as_str(), about.state.as_str()), ("changed", "removed"));
    let found = app::domain::on_main::of_build(&pr).await?;
    assert_eq!((found.contains_key(&home.id), found.contains_key(&about.id)), (true, true), "{found:?}");
    let line = format!("These 2 changes are already on main (build #{}), approved there.", m3.number);
    assert_eq!(app::domain::on_main::summary(&pr).await?, Some(line));
    Ok(())
}

/// Main's change was approved (on its pull request) by someone who has since left the organization: the copy waits
/// for review rather than settle on an approval that couldn't be given now (review of #675).
#[laravel::test]
async fn a_change_main_got_from_someone_who_left_waits(app: Application) -> laravel::Result<()> {
    let (w, _m2, ada) = main_moved_on(&app, &["web/home"]).await?;
    let org = w.project.organization_id;
    db::query!("DELETE FROM memberships WHERE organization_id = {org} AND user_id = {ada}").delete().await?;
    let pr =
        Box::pin(w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]))
            .await;
    assert!(app::domain::on_main::of_build(&pr).await?.contains_key(&snapshot(&pr, "web/home").await?.id));
    assert_eq!(snapshot(&pr, "web/home").await?.review, None, "ada may no longer approve here");
    assert_eq!(pr.review_state, "pending");
    Ok(())
}

/// A pull request that reverts a change main approved (its revert approved on the branch) and then applies it again:
/// the change is over the branch's own version, so it's the pull request's to review (review of #675).
#[laravel::test]
async fn reapplying_main_s_change_after_an_approved_revert_waits_for_review(app: Application) -> laravel::Result<()> {
    let (w, _m2, ada) = main_moved_on(&app, &["web/home"]).await?;
    // p1 is based on m2 (home green) and turns it red again; ada approves the revert on the branch
    let p1 = Box::pin(w.build_into(
        &app,
        "p1",
        "feat",
        "main",
        &["m2", "b1", "m1", "m0"],
        &[("web/home", RED), ("web/about", RED)],
    ))
    .await;
    review_as(p1, Some(ada), "approve", &[]).await?;
    let p2 = Box::pin(w.build_into(
        &app,
        "p2",
        "feat",
        "main",
        &["p1", "m2", "b1", "m1", "m0"],
        &[("web/home", GREEN), ("web/about", RED)],
    ))
    .await;
    assert_eq!(snapshot(&p2, "web/home").await?.state, "changed");
    assert_eq!(snapshot(&p2, "web/home").await?.review, None, "the branch's own change back");
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// Main's change is approved with the approval of the baseline row it copies, from that row's build: rejecting that
/// build withdraws it, and the pull request's build waits again (review of #675).
#[laravel::test]
async fn rejecting_the_build_main_s_approval_came_from_withdraws_it(app: Application) -> laravel::Result<()> {
    let (w, _m2, _) = main_moved_on(&app, &["web/home"]).await?;
    let pr =
        Box::pin(w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]))
            .await;
    assert_eq!(pr.review_state, "approved");
    let (pr_id, project_id) = (pr.id, w.project.id);
    let from: Option<i64> = db::query!(
        "SELECT inherited_from_build_id FROM baselines WHERE build_id = {pr_id} AND name = 'web/home' \
           AND approval = 'inherited'"
    )
    .scalar()
    .await?;
    let copied: Option<i64> = db::query!(
        "SELECT build_id FROM baselines WHERE project_id = {project_id} AND branch = 'main' AND name = 'web/home' \
           AND approval <> 'inherited' ORDER BY id DESC LIMIT 1"
    )
    .scalar()
    .await?;
    assert_eq!(from, copied, "keyed to the build of the row it copied");
    let from = from.expect("an inherited row");
    db::query!("UPDATE builds SET review_state = 'rejected' WHERE id = {from}").update().await?;
    let rejected = app::models::Build::find_or_fail(from).await?;
    assert_eq!(app::domain::inherited::unsettle_on_rejection(&rejected).await?, vec![pr_id]);
    let pr = app::models::Build::find_or_fail(pr_id).await?;
    assert_eq!((pr.review_state.as_str(), snapshot(&pr, "web/home").await?.review), ("pending", None));
    Ok(())
}

/// A change main has with no approval row behind it on main has nobody's approval to take: it waits (review of #675).
#[laravel::test]
async fn a_change_main_has_with_no_approval_row_waits(app: Application) -> laravel::Result<()> {
    let (w, _m2, _) = main_moved_on(&app, &["web/home"]).await?;
    let project_id = w.project.id;
    db::query!("DELETE FROM baselines WHERE project_id = {project_id} AND branch = 'main' AND name = 'web/home'")
        .delete()
        .await?;
    let pr =
        Box::pin(w.build_into(&app, "p1", "feat", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]))
            .await;
    let home = snapshot(&pr, "web/home").await?;
    assert!(app::domain::on_main::of_build(&pr).await?.contains_key(&home.id), "still counted as main's");
    assert_eq!((home.review, pr.review_state.as_str()), (None, "pending"));
    Ok(())
}
