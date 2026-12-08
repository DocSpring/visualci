//! visualci.yml across a branch's builds and a project's suites (sc-10997): settings the branch already approved
//! aren't asked for again, and a visualci.yml the suites share doesn't warn about rules for the other suites'
//! snapshots.

use app::models::{Build, Snapshot};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::retries::{project_token, run_on};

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
    approve_config(&one).await?;

    // Rebuilt (a rebase, a re-run) with the same file: the approval carries
    let two = run_on(&app, &token, feature, "f2", rule("a*"), &[("a.png", RED)]).await;
    assert_eq!(config_item(&two).await?.as_deref(), Some("approved"), "the same settings carry their approval");
    assert_ne!(two.review_state, "pending", "nothing left to review");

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
