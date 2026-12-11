//! visualci.yml across a branch's builds and a project's suites (sc-10997): settings the branch already approved
//! aren't asked for again, and a visualci.yml the suites share doesn't warn about rules for the other suites'
//! snapshots.

use app::models::{Build, Snapshot};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::retries::{project_token, run_on, run_with};

const RED: [u8; 3] = [255, 0, 0];

/// A visualci.yml with one ignore rule, for the snapshots `glob` matches.
fn rule(glob: &str) -> Value {
    json!({ "ignore": [{ "snapshots": glob, "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] }] })
}

async fn config_item(build: &Build) -> laravel::Result<Option<String>> {
    let item = Snapshot::query()
        .filter(Snapshot::build_id.eq(build.id) & Snapshot::platform.eq("visualci"))
        .first()
        .await?
        .expect("the build's visualci.yml item");
    Ok(item.review)
}

/// Approve the build's visualci.yml item as a review does: it reads approved, and the review names it.
async fn approve_config(build: &Build) -> laravel::Result<()> {
    let build_id = build.id;
    let id: i64 = db::query!("SELECT id FROM snapshots WHERE build_id = {build_id} AND platform = 'visualci'")
        .scalar()
        .await?
        .expect("the build's visualci.yml item");
    let ids = json!([id]);
    db::query!("UPDATE snapshots SET review = 'approved' WHERE id = {id}").update().await?;
    db::query!(
        "INSERT INTO reviews (build_id, action, snapshot_ids, source) VALUES ({build_id}, 'approve', {ids}, 'web')"
    )
    .insert()
    .await?;
    Ok(())
}

#[laravel::test]
async fn a_branchs_approved_visualci_yml_carries_to_its_next_build_with_the_same_file(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let feature = ("feature", "default");
    run_on(&app, &token, ("main", "default"), "c1", Value::Null, &[("a.png", RED)]).await;
    // Loosened settings on the branch: reviewed once
    let one = run_on(&app, &token, feature, "f1", rule("a*"), &[("a.png", RED)]).await;
    assert_eq!(config_item(&one).await?, None, "the loosened settings wait for review");
    // An agent scanning list_builds reads why it waits, not "unchanged" (docspring/fleetlayer #2212, 9 Dec 2026).
    let listed = crate::renderer::mcp(&app, &token, "list_builds", json!({ "branch": "feature" })).await;
    assert_eq!(listed["builds"][0]["changes"], "visualci.yml changed", "{listed}");
    approve_config(&one).await?;

    // Rebuilt (a rebase, a re-run) with the same file: the approval carries
    let two = run_on(&app, &token, feature, "f2", rule("a*"), &[("a.png", RED)]).await;
    assert_eq!(config_item(&two).await?.as_deref(), Some("approved"), "the same settings carry their approval");
    assert_ne!(two.review_state, "pending", "nothing left to review");
    let check = app::domain::carried_approvals::summary(two.id).await?.unwrap_or_default();
    assert!(check.contains("visualci.yml approved earlier on this branch by"), "the check says so: {check}");
    // Reviewed again by hand in this build: the check stops naming the earlier approver
    approve_config(&two).await?;
    let check = app::domain::carried_approvals::summary(two.id).await?.unwrap_or_default();
    assert!(!check.contains("visualci.yml approved earlier"), "this build's own review counts: {check}");

    // Other settings wait for review; once those are approved, going back to the first waits too
    let three = run_on(&app, &token, feature, "f3", rule("b*"), &[("a.png", RED)]).await;
    assert_eq!(config_item(&three).await?, None, "other settings wait for review");
    approve_config(&three).await?;
    let four = run_on(&app, &token, feature, "f4", rule("a*"), &[("a.png", RED)]).await;
    assert_eq!(config_item(&four).await?, None, "going back to settings approved before is reviewed again");

    // Another branch's approval doesn't carry
    let other = run_on(&app, &token, ("other", "default"), "o1", rule("b*"), &[("a.png", RED)]).await;
    assert_eq!(config_item(&other).await?, None, "another branch's approval doesn't count");
    Ok(())
}

/// On `branch`, a build with settings `rule("a*")` whose visualci.yml item is approved, after main's first build.
async fn approved_on(app: &Application, token: &str, branch: &str) -> laravel::Result<()> {
    run_on(app, token, ("main", "default"), &format!("{branch}0"), Value::Null, &[("a.png", RED)]).await;
    let first = run_on(app, token, (branch, "default"), &format!("{branch}1"), rule("a*"), &[("a.png", RED)]).await;
    approve_config(&first).await
}

#[laravel::test]
async fn settings_rejected_reverted_or_questioned_since_their_approval_wait_for_review(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;

    // Rejected in a later build, as a retry of it leaves it: read rejected, with no review naming the new item
    approved_on(&app, &token, "rejected").await?;
    let two = run_on(&app, &token, ("rejected", "default"), "rejected2", rule("a*"), &[("a.png", RED)]).await;
    let two_id = two.id;
    db::query!("UPDATE snapshots SET review = 'rejected' WHERE build_id = {two_id} AND platform = 'visualci'")
        .update()
        .await?;
    let three = run_on(&app, &token, ("rejected", "default"), "rejected3", rule("a*"), &[("a.png", RED)]).await;
    assert_eq!(config_item(&three).await?, None, "settings rejected since wait for review");

    // Reverted (a build with no item: its settings hide no more than its base's), then put back
    approved_on(&app, &token, "reverted").await?;
    run_on(&app, &token, ("reverted", "default"), "reverted2", Value::Null, &[("a.png", RED)]).await;
    let back = run_on(&app, &token, ("reverted", "default"), "reverted3", rule("a*"), &[("a.png", RED)]).await;
    assert_eq!(config_item(&back).await?, None, "settings put back after a revert wait for review");

    // An open thread on visualci.yml needs an answer first
    approved_on(&app, &token, "asked").await?;
    let project_id = three.project_id;
    db::query!(
        "INSERT INTO comment_threads (pid, project_id, branch, snapshot_name, platform) \
         VALUES (gen_random_uuid(), {project_id}, 'asked', 'visualci.yml', 'visualci')"
    )
    .insert()
    .await?;
    let asked = run_on(&app, &token, ("asked", "default"), "asked2", rule("a*"), &[("a.png", RED)]).await;
    assert_eq!(config_item(&asked).await?, None, "an open thread on visualci.yml blocks carrying");
    Ok(())
}

#[laravel::test]
async fn a_shared_visualci_ymls_rule_for_another_suites_snapshots_does_not_warn(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let shared = json!({ "ignore": [
        { "snapshots": "invoice*", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] },
        { "snapshots": "nowhere*", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] },
    ] });
    run_on(&app, &token, ("main", "pdf"), "c1", shared.clone(), &[("invoice.png", RED)]).await;
    let web = run_on(&app, &token, ("main", "web"), "c2", shared, &[("home.png", RED)]).await;
    let warnings = web.warnings.to_string();
    assert!(!warnings.contains("\\\"invoice*\\\""), "the pdf suite's rule doesn't warn in the web suite: {warnings}");
    assert!(
        warnings.contains("\\\"nowhere*\\\" in visualci.yml matched no snapshot in this build or any other suite"),
        "a rule that matches nothing anywhere still warns: {warnings}"
    );
    Ok(())
}

/// A finished build of `(suite, branch)` at `commit` (its `parents` nearest first) with this visualci.yml and one
/// screenshot of this colour: off main, pull request #7's.
async fn built(
    app: &Application,
    token: &str,
    (suite, branch): (&str, &str),
    commit: &str,
    parents: &[&str],
    config: Value,
    rgb: [u8; 3],
) -> Build {
    let mut body =
        json!({ "commit": commit, "branch": branch, "name": suite, "config": config, "parent_commits": parents });
    if branch != "main" {
        body["pr_number"] = json!(7);
        body["base_branch"] = json!("main");
    }
    run_with(app, token, body, &[("a.png", rgb)]).await
}

/// A pull request's approved visualci.yml carries to its base branch's build at the merge commit, whichever build that
/// build compares with. DocSpring #1506 (9 Dec 2026): browser's main build at the merge compared with the pull
/// request's own build (main's browser build at the first parent waited for review) and was fine; pdf's compared with
/// main's approved build at the first parent, from before the change, and asked for the approved settings again on
/// every main build after it.
#[laravel::test]
async fn a_merged_pull_request_s_approved_visualci_yml_carries_to_main_whatever_its_build_compares_with(
    app: Application,
) -> laravel::Result<()> {
    const GREEN: [u8; 3] = [0, 255, 0];
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let run = async |suite: &str, branch: &str, commit: &str, parents: &[&str], config: Value, rgb: [u8; 3]| {
        built(&app, &token, (suite, branch), commit, parents, config, rgb).await
    };
    // main: pdf unchanged at c2 (approved); browser changed there, still waiting for review
    for suite in ["pdf", "browser"] {
        run(suite, "main", "c1", &[], Value::Null, RED).await;
    }
    run("pdf", "main", "c2", &["c1"], Value::Null, RED).await;
    let waiting = run("browser", "main", "c2", &["c1"], Value::Null, GREEN).await;
    assert_eq!(waiting.review_state, "pending");

    // The pull request loosens the settings: pdf's build compares with main's c2, browser's with c1. Both approved.
    let via = app::domain::reviews::Via::default();
    let mut pr = Vec::new();
    for (suite, rgb) in [("pdf", RED), ("browser", GREEN)] {
        let b = run(suite, "feature", "f1", &["c2", "c1"], rule("a*"), rgb).await;
        let b = app::domain::reviews::review(b, None, &via, "approve", None, None).await?.expect("approved");
        assert_eq!(config_item(&b).await?.as_deref(), Some("approved"));
        pr.push(b);
    }
    assert_ne!(pr[0].base_build_id, pr[1].base_build_id, "the two suites' builds had different bases");
    app::domain::baselines::record_merge(pr[0].project_id, "feature", "main", "m1", Some("f1")).await?;

    // main at the merge commit: neither suite asks for the settings again
    for (suite, rgb) in [("pdf", RED), ("browser", GREEN)] {
        let b = run(suite, "main", "m1", &["c2", "f1", "c1"], rule("a*"), rgb).await;
        assert_ne!(b.review_state, "pending", "{suite} carries the pull request's approval");
        let item =
            Snapshot::query().filter(Snapshot::build_id.eq(b.id) & Snapshot::platform.eq("visualci")).first().await?;
        assert!(item.as_ref().is_none_or(|i| i.review.as_deref() == Some("approved")), "{suite}: {item:?}");
    }
    let pdf = Build::query().filter(Build::name.eq("pdf") & Build::commit_sha.eq("m1")).first().await?.unwrap();
    let check = app::domain::carried_approvals::summary(pdf.id).await?.unwrap_or_default();
    assert!(check.contains("visualci.yml approved in pull request #7 by"), "the check names it: {check}");

    // Other settings at a later merge wait for review: only what the pull request approved carries
    let other = run("pdf", "main", "m2", &["m1", "c2", "f1", "c1"], rule("b*"), RED).await;
    assert_eq!(config_item(&other).await?, None, "settings nobody approved wait");
    Ok(())
}

/// The project's pdf suite, one red screenshot a build: [`built`] with the token.
struct Pdf<'a> {
    app: &'a Application,
    token: String,
}

impl Pdf<'_> {
    async fn run(&self, branch: &str, commit: &str, parents: &[&str], config: Value) -> Build {
        built(self.app, &self.token, ("pdf", branch), commit, parents, config, RED).await
    }
}

/// main's first pdf build at c1, then "feature" loosening the settings at f1, its visualci.yml approved, merged at m1.
/// The suite and the pull request's build.
async fn merged_feature(app: &Application) -> laravel::Result<(Pdf<'_>, Build)> {
    fixtures::blob_store().await?;
    let pdf = Pdf { app, token: project_token().await? };
    pdf.run("main", "c1", &[], Value::Null).await;
    let pr = pdf.run("feature", "f1", &["c1"], rule("a*")).await;
    approve_config(&pr).await?;
    app::domain::baselines::record_merge(pr.project_id, "feature", "main", "m1", Some("f1")).await?;
    Ok((pdf, pr))
}

/// A merged pull request's approved settings carry only until the branch moves past the merge, and never over the
/// branch's own rejection of them: going back to them later (main's own push, a revert of a revert) is reviewed
/// again, and settings main rejected since aren't approved by a pull request.
#[laravel::test]
async fn a_merged_pull_request_s_settings_don_t_carry_past_a_newer_anchor_or_main_s_rejection(
    app: Application,
) -> laravel::Result<()> {
    let (pdf, _pr) = merged_feature(&app).await?;

    // main goes back to no rule (nothing to review: its build is approved, the newer anchor), then to the rule again
    let back = pdf.run("main", "m2", &["m1", "c1", "f1"], Value::Null).await;
    assert_ne!(back.review_state, "pending");
    let again = pdf.run("main", "m3", &["m2", "m1", "c1", "f1"], rule("a*")).await;
    assert_eq!(config_item(&again).await?, None, "the merge is behind the anchor: reviewed again");

    // A merge since the anchor, but main rejected those very settings after the pull request's approval
    let pr2 = pdf.run("feature2", "g1", &["m3", "m2"], rule("a*")).await;
    approve_config(&pr2).await?;
    let main_id = again.id;
    db::query!(
        "UPDATE snapshots SET review = 'rejected', updated_at = now() + interval '1 second' \
         WHERE build_id = {main_id} AND platform = 'visualci'"
    )
    .update()
    .await?;
    app::domain::baselines::record_merge(pr2.project_id, "feature2", "main", "m4", Some("g1")).await?;
    let after = pdf.run("main", "m4", &["m3", "g1", "m2", "m1", "c1", "f1"], rule("a*")).await;
    assert_eq!(config_item(&after).await?, None, "main's rejection holds");
    Ok(())
}

/// Each merged pull request's approval carries on its own: only its builds from before it merged count (a branch name
/// used again later approves nothing for the merge), and a visualci.yml thread left open on it blocks only its own
/// carry, never the branch's.
#[laravel::test]
async fn a_merged_pull_request_carries_only_its_own_pre_merge_approval_and_threads(
    app: Application,
) -> laravel::Result<()> {
    let (pdf, pr) = merged_feature(&app).await?;
    // The branch name used again after the merge: its approval of other settings isn't the merged pull request's
    let reused = pdf.run("feature", "f9", &["m1", "c1"], rule("b*")).await;
    approve_config(&reused).await?;
    let other = pdf.run("main", "m2", &["m1", "c1", "f1"], rule("b*")).await;
    assert_eq!(config_item(&other).await?, None, "an approval made after the merge doesn't carry");

    // A visualci.yml thread left open on the merged branch: its approval waits for the answer...
    let project_id = pr.project_id;
    db::query!(
        "INSERT INTO comment_threads (pid, project_id, branch, snapshot_name, platform) \
         VALUES (gen_random_uuid(), {project_id}, 'feature', 'visualci.yml', 'visualci')"
    )
    .insert()
    .await?;
    let merged = pdf.run("main", "m3", &["m2", "m1", "c1", "f1"], rule("a*")).await;
    assert_eq!(config_item(&merged).await?, None, "the merged pull request's thread holds its own approval");
    // ...but main's own approval of those settings still carries to main's next build
    approve_config(&merged).await?;
    let next = pdf.run("main", "m4", &["m3", "m2", "m1", "c1", "f1"], rule("a*")).await;
    assert_eq!(config_item(&next).await?.as_deref(), Some("approved"), "main's own approval isn't held by it");
    Ok(())
}

/// A pull request's approved visualci.yml carries to its merge queue build after a later build of the pull request,
/// compared with the approved build itself, had no item to approve (#761, 11 Dec 2026: journeys build 5268 kept 5267's
/// approved settings, and queue build 5272, compared with main, asked for them again). A later build that went back to
/// stricter settings still stops it.
#[laravel::test]
async fn a_pull_requests_approved_visualci_yml_carries_to_its_merge_queue_build(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let run = async |branch: &str, pr: Option<i32>, commit: &str, parents: &[&str], config: Value| {
        let mut body =
            json!({ "commit": commit, "branch": branch, "name": "pdf", "config": config, "parent_commits": parents });
        if let Some(pr) = pr {
            body["pr_number"] = json!(pr);
            body["base_branch"] = json!("main");
        }
        run_with(&app, &token, body, &[("a.png", RED)]).await
    };
    let item = async |build: &Build| -> laravel::Result<Option<Option<String>>> {
        let found = Snapshot::query()
            .filter(Snapshot::build_id.eq(build.id) & Snapshot::platform.eq("visualci"))
            .first()
            .await?;
        Ok(found.map(|s| s.review))
    };
    let via = app::domain::reviews::Via::default();
    let approve = async |b: Build| app::domain::reviews::review(b, None, &via, "approve", None, None).await;
    run("main", None, "c1", &[], Value::Null).await;

    // #7 loosens the settings, approved; its next build, compared with that one, has no item
    approve(run("feature", Some(7), "f1", &["c1"], rule("a*")).await).await?.expect("approved");
    let second = run("feature", Some(7), "f2", &["f1", "c1"], rule("a*")).await;
    assert_eq!(item(&second).await?, None, "compared with the approved build, nothing to approve");
    // Its queue build compares with main, shows the settings again, and carries #7's approval
    let queue =
        run(&format!("gh-readonly-queue/main/pr-7-{}", "a".repeat(40)), None, "q7", &["c1", "f2", "f1"], rule("a*"))
            .await;
    assert_eq!(item(&queue).await?, Some(Some("approved".into())), "#7's approval carries to its queue build");
    assert_ne!(queue.review_state, "pending");

    // #8 approved the same settings, then went back to main's: its queue build with them again waits
    approve(run("revert", Some(8), "r1", &["c1"], rule("a*")).await).await?.expect("approved");
    let reverted = run("revert", Some(8), "r2", &["r1", "c1"], Value::Null).await;
    assert_eq!(item(&reverted).await?, None, "stricter than its base: no item");
    let queue =
        run(&format!("gh-readonly-queue/main/pr-8-{}", "b".repeat(40)), None, "q8", &["c1", "r2", "r1"], rule("a*"))
            .await;
    assert_eq!(item(&queue).await?, Some(None), "settings dropped since their approval wait for review");

    // #7 then #8 in one group: #8's newer approval doesn't count, since it went back, but #7's still carries. #7's
    // entry has a change waiting for review, so #8's compares with main, not with it.
    let entry = json!({ "commit": "g7", "branch": format!("gh-readonly-queue/main/pr-7-{}", "c".repeat(40)),
        "name": "pdf", "config": rule("a*"), "parent_commits": ["c1", "f2", "f1"] });
    assert_eq!(run_with(&app, &token, entry, &[("a.png", [0, 255, 0])]).await.review_state, "pending");
    let group = run(
        &format!("gh-readonly-queue/main/pr-8-{}", "d".repeat(40)),
        None,
        "g8",
        &["g7", "r2", "r1", "c1"],
        rule("a*"),
    )
    .await;
    assert_eq!(item(&group).await?, Some(Some("approved".into())), "#7's approval carries to the group's build");
    Ok(())
}

/// A pull request build compared with main from before main approved new settings shows them as its own change. When
/// its settings are exactly main's newest approved build's, its visualci.yml item is approved as already on main
/// (#765's journeys build 5282 asked for #761's settings, already approved on main, 11 Dec 2026). Settings of its own
/// still wait.
#[laravel::test]
async fn settings_main_approved_since_a_pull_request_left_it_are_already_on_main(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let via = app::domain::reviews::Via::default();
    let run = async |branch: &str, commit: &str, parents: &[&str], config: Value| {
        let mut body =
            json!({ "commit": commit, "branch": branch, "name": "pdf", "config": config, "parent_commits": parents });
        if branch != "main" {
            body["pr_number"] = json!(9);
            body["base_branch"] = json!("main");
        }
        run_with(&app, &token, body, &[("a.png", RED)]).await
    };
    run("main", "c1", &[], Value::Null).await;
    // main loosens its settings at c2, approved there
    let c2 = run("main", "c2", &["c1"], rule("a*")).await;
    let c2_id = c2.id;
    app::domain::reviews::review(c2, None, &via, "approve", None, None).await?.expect("approved");

    // A pull request off c1 whose file has main's new settings (CI builds its merge with main): compared with c1, it
    // shows them
    let pr = run("feature", "f1", &["c1"], rule("a*")).await;
    let item =
        Snapshot::query().filter(Snapshot::build_id.eq(pr.id) & Snapshot::platform.eq("visualci")).first().await?;
    let item = item.expect("main's new settings show against c1");
    assert_eq!(item.review.as_deref(), Some("approved"), "main's approved settings are already on main");
    assert_ne!(pr.review_state, "pending");
    let check = app::domain::on_main::summary(&pr).await?.unwrap_or_default();
    assert!(check.contains("visualci.yml's settings are already on main (build #"), "the check says so: {check}");

    // Main's build rejected since: the approval is withdrawn, and the build waits again
    let c2 = c2_id;
    db::query!("UPDATE builds SET review_state = 'rejected' WHERE id = {c2}").update().await?;
    let rejected = app::models::Build::find_or_fail(c2).await?;
    assert_eq!(app::domain::inherited::unsettle_on_rejection(&rejected).await?, vec![pr.id]);
    assert_eq!(config_item(&pr).await?, None, "the item waits for review again");
    assert_eq!(app::models::Build::find_or_fail(pr.id).await?.review_state, "pending");
    assert_eq!(app::domain::on_main::summary(&pr).await?, None, "and the check no longer credits main");

    // Settings of its own wait for review
    let own = run("other", "o1", &["c1"], rule("b*")).await;
    assert_eq!(config_item(&own).await?, None, "the pull request's own settings wait");
    Ok(())
}
