//! A rebased branch carries its approval of the same change (or the same added snapshot) to its new build, and only
//! then: not another branch's or environment's, not one withdrawn, rejected or superseded, and not past a failure, an
//! open comment thread or a part not yet carried.

use super::*;

/// The baseline rows a build recorded for a snapshot: (approval, approved_by, review_id).
async fn rows_of(build: &Build, name: &str) -> laravel::Result<Vec<(String, Option<i64>, Option<i64>)>> {
    let id = build.id;
    let rows =
        db::query!("SELECT approval, approved_by, review_id FROM baselines WHERE build_id = {id} AND name = {name}")
            .select()
            .await?;
    rows.iter().map(|r| Ok((r.try_get("approval")?, r.try_get("approved_by")?, r.try_get("review_id")?))).collect()
}

/// The newest review's id on a build.
async fn last_review(build: &Build) -> laravel::Result<i64> {
    let id = build.id;
    Ok(db::query!("SELECT MAX(id) FROM reviews WHERE build_id = {id}").scalar().await?.unwrap_or_default())
}

/// DocSpring PR #1487: a pull request approves a new snapshot, main moves on, and the rebased pull request's build
/// sends the same file again. The anchor is now main's newer build, so the branch's earlier approval no longer counts
/// as a baseline and the snapshot is added again: it carries the earlier approval, attributed to its reviewer and
/// review, and the build is approved (its check passes).
#[laravel::test]
async fn a_rebased_branch_carries_its_approval_of_an_identical_added_snapshot(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let p1 = review_as(p1, Some(ada.id), "approve", &[]).await?;
    assert_eq!(p1.review_state, "approved");
    let review = last_review(&p1).await?;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    assert!(m2.id > p1.id);

    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(p2.base_build_id, Some(m2.id));
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", Some("approved")));
    assert_eq!(rows_of(&p2, "web/new").await?, vec![("carried".to_string(), Some(ada.id), Some(review))]);
    assert_eq!((p2.conclusion.as_deref(), p2.review_state.as_str()), (Some("changes"), "approved"));
    // The check says where the approval came from.
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let check = app::forge::checks::check_for(&p2, &w.project, &org).await?;
    assert_eq!(check.conclusion.as_deref(), Some("success"));
    let line = format!("1 change approved earlier on this branch by Ada (build #{}).", p1.number);
    assert!(check.summary.contains(&line), "{}", check.summary);
    Ok(())
}

/// Part 1 of the same report: `approved_elsewhere` finds an added snapshot's approval on its own branch's earlier
/// build, as it does on other branches.
#[laravel::test]
async fn approved_elsewhere_finds_an_added_snapshots_approval_earlier_on_its_branch(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let p1 = review_as(p1, Some(ada.id), "approve", &[]).await?;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!(new.state, "added");
    let found = baselines::approved_elsewhere(p2.id).await?;
    let hint = found.get(&new.id).expect("the earlier approval on the branch is found");
    assert_eq!((hint.branch.as_str(), hint.build), ("feature", p1.number));
    assert_eq!(hint.snapshot_id, snapshot(&p1, "web/new").await?.pid);
    assert_eq!(hint.approved_by.as_deref(), Some("Ada"));
    Ok(())
}

/// The same test's images with bytes of their own: the same pixels (and fingerprints) as `w`'s, another file.
fn reencoded(w: &World) -> World {
    World { project: w.project.clone(), token: w.token.clone(), nonce: format!("{}-again", w.nonce) }
}

/// A changed snapshot carries an approval when the reviewer saw this very diff: the same new version over the same base.
/// (The same file passes already when it's compared, as an image approved on the branch: here the new version is
/// another file with the same pixels, as a re-encoded screenshot or a PDF drawn by a newer renderer would be.)
#[laravel::test]
async fn a_rebased_branch_carries_its_approval_of_an_identical_change(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(states(&p1).await?, vec![("web/home".into(), "changed".into())]);
    let p1 = w.approve(p1).await;
    let review = last_review(&p1).await?;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;

    let p2 = reencoded(&w).build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    let home = snapshot(&p2, "web/home").await?;
    assert_ne!(home.source_blob, snapshot(&p1, "web/home").await?.source_blob, "another file");
    assert_eq!(
        (home.state.as_str(), home.review.as_deref()),
        ("changed", Some("approved")),
        "red to green, as approved"
    );
    assert_eq!(rows_of(&p2, "web/home").await?, vec![("carried".to_string(), None, Some(review))]);
    assert_eq!(p2.review_state, "approved");
    Ok(())
}

/// Review of #289: once the branch approved another version, going back to an older approved one is a regression
/// (the fix of a change approved by mistake, undone): it waits for review. A pull request branch: green to blue
/// approved, blue to green approved, then green to blue again.
#[laravel::test]
async fn a_change_the_branch_moved_away_from_doesnt_carry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.approve(p1).await;
    let p2 = w.build_into(&app, "p2", "feature", "main", &["p1", "m1", "m0"], &[("web/home", BLUE)]).await;
    w.approve(p2).await;
    let p3 = w.build_into(&app, "p3", "feature", "main", &["p2", "p1", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(states(&p3).await?, vec![("web/home".into(), "changed".into())]);
    w.approve(p3).await;
    let p4 = w.build_into(&app, "p4", "feature", "main", &["p3", "p2", "p1", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&p4, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None), "the regression waits for review");
    assert_eq!(p4.review_state, "pending");
    Ok(())
}

/// The same on the default branch: a change approved by mistake, its fix approved, and the bug back.
#[laravel::test]
async fn a_regression_on_the_default_branch_doesnt_carry_the_mistaken_approval(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.approve(m2).await;
    let m3 = w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", RED)]).await;
    assert_eq!(states(&m3).await?, vec![("web/home".into(), "changed".into())]);
    w.approve(m3).await;
    let m4 = w.build(&app, "m4", "main", &["m3", "m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    let home = snapshot(&m4, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None));
    assert_eq!(m4.review_state, "pending");
    Ok(())
}

/// The same new version over a different base is a different diff: it waits for review, with the earlier approval as
/// a hint.
#[laravel::test]
async fn a_change_over_a_different_base_waits_with_the_earlier_approval_as_a_hint(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let p1 = w.approve(p1).await;
    // main changes the page meanwhile, and that's approved.
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(m2.review_state, "pending");
    w.approve(m2).await;

    let p2 = reencoded(&w).build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    let home = snapshot(&p2, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None), "not carried: blue to green");
    assert_eq!(rows_of(&p2, "web/home").await?, vec![]);
    assert_eq!(p2.review_state, "pending");
    let found = baselines::approved_elsewhere(p2.id).await?;
    assert_eq!(found.get(&home.id).map(|h| h.build), Some(p1.number), "the earlier approval stays a hint");
    Ok(())
}

/// Another branch's approval of the same content is a hint only: it approves nothing.
#[laravel::test]
async fn another_branchs_approval_of_the_same_content_is_only_a_hint(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let x =
        w.build_into(&app, "x1", "feature-x", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let x = w.approve(x).await;
    let y =
        w.build_into(&app, "y1", "feature-y", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let new = snapshot(&y, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None));
    assert_eq!(y.review_state, "pending");
    assert_eq!(recorded(&y).await?, 0);
    let found = baselines::approved_elsewhere(y.id).await?;
    assert_eq!(found.get(&new.id).map(|h| (h.branch.as_str(), h.build)), Some(("feature-x", x.number)));
    Ok(())
}

/// An approval a later build of the branch rejected for the same content no longer carries (nor shows as a hint): the
/// newest verdict stands, and the snapshot waits for review.
#[laravel::test]
async fn an_approval_a_later_rejection_superseded_doesnt_carry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    w.approve(p1).await;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review.as_deref(), Some("approved"), "carried");
    // The reviewer looks again and rejects it after all.
    let p2 = review_as(p2, None, "reject", &["web/new"]).await?;
    assert_eq!(p2.review_state, "rejected");

    w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", RED)]).await;
    let p3 = w
        .build_into(&app, "p3", "feature", "main", &["m3", "m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    let new = snapshot(&p3, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None), "the rejection isn't carried either");
    assert_eq!(p3.review_state, "pending");
    assert!(!baselines::approved_elsewhere(p3.id).await?.contains_key(&new.id), "no hint from a superseded approval");
    Ok(())
}

/// An approval withdrawn in its own build (rejected afterwards) doesn't carry.
#[laravel::test]
async fn a_withdrawn_approval_doesnt_carry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let p1 = w.approve(p1).await;
    let p1 = review_as(p1, None, "reject", &["web/new"]).await?;
    assert_eq!(recorded(&p1).await?, 0, "the approval's baseline was withdrawn");
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None));
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// The pull request of the rebase tests: main at m1, the branch adds `web/new` (approved) at p1, main moves to m2.
async fn approved_then_rebased(w: &World, app: &Application) -> laravel::Result<Build> {
    w.build(app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let p1 = w.approve(p1).await;
    w.build(app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    Ok(p1)
}

/// Review of #289: an open comment thread blocks approving a snapshot, so it blocks carrying an approval too.
#[laravel::test]
async fn an_open_comment_thread_keeps_a_snapshot_from_carrying(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let p1 = approved_then_rebased(&w, &app).await?;
    let (project_id, pid, build_id) = (w.project.id, laravel::str::uuid7(), p1.id);
    db::query!(
        "INSERT INTO comment_threads (pid, project_id, branch, snapshot_name, build_id) \
         VALUES ({pid}, {project_id}, 'feature', 'web/new', {build_id})"
    )
    .insert()
    .await?;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review, None);
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// A build-level review note (a rejection's comment on a whole build, sc-11779) holds every change on its branch, so
/// none carries while it's open (`merge_queue`'s tests: a pull request's note doesn't hold its queue build).
#[laravel::test]
async fn a_branch_s_review_note_keeps_its_changes_from_carrying(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let p1 = approved_then_rebased(&w, &app).await?;
    let (project_id, build_id) = (w.project.id, p1.id);
    db::query!(
        "INSERT INTO comment_threads (pid, project_id, branch, snapshot_name, build_id) \
         VALUES (gen_random_uuid(), {project_id}, 'feature', '', {build_id})"
    )
    .insert()
    .await?;
    let shots = [("web/home", RED), ("web/new", GREEN)];
    let p2 = w.build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &shots).await;
    assert_eq!(snapshot(&p2, "web/new").await?.review, None, "the branch's note holds it");
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// Review of #289: a carried approval stands only while the approval it came from does. p1 approves, p2 carries it,
/// p1's approval is withdrawn: p3 doesn't carry it from p2.
#[laravel::test]
async fn a_withdrawn_approval_doesnt_carry_through_its_carried_copy(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let p1 = approved_then_rebased(&w, &app).await?;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review.as_deref(), Some("approved"), "carried");
    review_as(p1, None, "reject", &["web/new"]).await?;
    w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", RED)]).await;
    let p3 = w
        .build_into(&app, "p3", "feature", "main", &["m3", "m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(snapshot(&p3, "web/new").await?.review, None);
    assert_eq!(p3.review_state, "pending");
    Ok(())
}

/// Review of #289: a build that concludes after a newer build of the branch rejected the content doesn't carry it.
#[laravel::test]
async fn a_build_concluding_late_doesnt_carry_what_a_newer_build_rejected(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    approved_then_rebased(&w, &app).await?;
    let files = [("web/home", RED), ("web/new", GREEN)];
    let slow =
        Box::pin(w.start(&app, "p2", "feature", Some(("main", Some(1))), &["m2", "m1", "m0"], &files, json!({}))).await;
    let p3 = w.build_into(&app, "p3", "feature", "main", &["m2", "m1", "m0"], &files).await;
    assert_eq!(snapshot(&p3, "web/new").await?.review.as_deref(), Some("approved"), "carried");
    review_as(p3, None, "reject", &["web/new"]).await?;
    let p2 = Box::pin(w.finish(&app, &slow)).await;
    assert_eq!(snapshot(&p2, "web/new").await?.review, None);
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// Second review of #289: what counts is when the rejection was made, not which build it's in. A newer build's
/// approval, then the same content rejected on an older build still waiting: the approval doesn't carry.
#[laravel::test]
async fn a_rejection_on_an_older_build_made_after_the_approval_stops_it(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let files = [("web/home", RED), ("web/new", GREEN)];
    let older = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &files).await;
    let newer = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &files).await;
    assert!(older.id < newer.id);
    assert_eq!(snapshot(&newer, "web/new").await?.state, "added");
    w.approve(newer).await;
    review_as(older, None, "reject", &["web/new"]).await?;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w.build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &files).await;
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None));
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// Review of #289: a build with a failed snapshot concludes failed, and carries nothing.
#[laravel::test]
async fn a_build_with_a_failure_carries_nothing(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    approved_then_rebased(&w, &app).await?;
    let p2 = w
        .build_failing(
            &app,
            "p2",
            "feature",
            &["m2", "m1", "m0"],
            &[("web/home", RED), ("web/new", GREEN), ("web/missing", [9, 9, 9])],
            &["web/missing"],
        )
        .await;
    assert_eq!(snapshot(&p2, "web/missing").await?.state, "failed");
    assert_eq!(p2.conclusion.as_deref(), Some("failed"));
    assert_eq!(snapshot(&p2, "web/new").await?.review, None);
    assert_eq!(recorded(&p2).await?, 0);
    Ok(())
}

/// A visualci.yml item waiting for review keeps the build pending, whatever carried.
#[laravel::test]
async fn a_pending_visualci_yml_item_keeps_a_carried_build_pending(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    approved_then_rebased(&w, &app).await?;
    let config =
        json!({ "ignore": [{ "snapshots": "web/**", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] }] });
    let p2 = w
        .build_with(
            &app,
            "p2",
            "feature",
            "main",
            &["m2", "m1", "m0"],
            &[("web/home", RED), ("web/new", GREEN)],
            json!({ "config": config }),
        )
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review.as_deref(), Some("approved"), "carried");
    let all = app::domain::snapshots::of_build(p2.id).await?;
    assert!(all.iter().any(|s| s.platform == "visualci" && s.review.is_none()), "a visualci.yml item waits");
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// Only some changes carried: the rest wait, and so does the build.
#[laravel::test]
async fn a_partly_carried_build_waits_for_the_rest(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    approved_then_rebased(&w, &app).await?;
    let p2 = w
        .build_into(
            &app,
            "p2",
            "feature",
            "main",
            &["m2", "m1", "m0"],
            &[("web/home", RED), ("web/new", GREEN), ("web/other", BLUE)],
        )
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review.as_deref(), Some("approved"));
    assert_eq!(snapshot(&p2, "web/other").await?.review, None);
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// An approval in another environment of the branch (a CI job that names its own) doesn't carry.
#[laravel::test]
async fn another_environments_approval_doesnt_carry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let files = [("web/home", RED), ("web/new", GREEN)];
    let staging =
        w.build_with(&app, "p1", "feature", "main", &["m1", "m0"], &files, json!({ "environment": "staging" })).await;
    assert_eq!(staging.environment, "staging");
    w.approve(staging).await;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w.build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &files).await;
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None));
    assert_eq!(p2.review_state, "pending");
    Ok(())
}
