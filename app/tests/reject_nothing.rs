//! Rejecting needs something to reject: a build with no changes and no failures refuses it ("build #N has no changes
//! to reject"), over MCP and in the web app, rather than recording "Rejected" on a build that stays approved. A build
//! with only failed snapshots can still be rejected, and so can one with changes.

use app::models::{Build, Organization, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::mcp_uploads::call;
use crate::retries::run_on;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// A project `web` with a CI token, and an admin of its organization: (token, the web app's project path, admin).
async fn world() -> laravel::Result<(String, String, User)> {
    let slug = format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..]);
    let org: Organization = fixtures::organization(&slug).await?;
    let project = fixtures::project(&org, "web").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    let email = format!("{}@example.com", laravel::str::uuid7());
    let admin = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: email, staff: false }).await?;
    fixtures::member(&org, &admin, "admin").await?;
    Ok((token, format!("/api/ui/orgs/{slug}/projects/web"), admin))
}

/// Reject build `build` over MCP: (refused, the answer).
async fn reject_mcp(app: &Application, token: &str, build: &Build) -> (bool, Value) {
    call(app, token, "review", json!({ "build": build.number, "action": "reject" })).await
}

/// Reject build `build` in the web app: (status, the answer).
async fn reject_web(app: &Application, base: &str, admin: &User, build: &Build) -> (u16, Value) {
    let answer = app
        .post(format!("{base}/builds/{}/review", build.number))
        .acting_as(admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "reject" }))
        .await;
    (answer.status().as_u16(), answer.json().clone())
}

/// Fail a changed snapshot as its test would have, so the build has only a failure (an unchanged one's row is read
/// from the build it matched, not stored).
async fn fail(build: &Build, name: &str) -> laravel::Result<()> {
    let id = build.id;
    db::query!("UPDATE snapshots SET state = 'failed', error = 'test crashed' WHERE build_id = {id} AND name = {name}")
        .update()
        .await?;
    db::query!("UPDATE builds SET conclusion = 'failed', review_state = 'none' WHERE id = {id}").update().await?;
    Ok(())
}

#[laravel::test]
async fn a_build_with_nothing_to_reject_refuses_a_rejection_and_one_with_failures_or_changes_takes_it(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (token, base, admin) = world().await?;
    let run = |branch, commit, rgb| {
        let (app, token) = (&app, token.as_str());
        async move { run_on(app, token, (branch, "default"), commit, Value::Null, &[("a.png", rgb)]).await }
    };
    run("main", "c1", RED).await;

    // No changes, no failures: refused both ways, and the build is as it was
    for (n, branch, commit) in [(2, "same", "s2"), (3, "same-web", "s3")] {
        let same = run(branch, commit, RED).await;
        assert_eq!(same.conclusion.as_deref(), Some("unchanged"));
        let refusal = format!("build #{} has no changes to reject", same.number);
        if n == 2 {
            let (refused, answer) = reject_mcp(&app, &token, &same).await;
            assert!(refused && answer.to_string().contains(&refusal), "{answer}");
        } else {
            let (status, answer) = reject_web(&app, &base, &admin, &same).await;
            assert!((400..500).contains(&status) && answer.to_string().contains(&refusal), "{status} {answer}");
        }
        let after = Build::find_or_fail(same.id).await?;
        assert_eq!(after.review_state, same.review_state, "build #{}", same.number);
        let id = same.id;
        let reviews: Option<i64> = db::query!("SELECT COUNT(*) FROM reviews WHERE build_id = {id}").scalar().await?;
        assert_eq!(reviews, Some(0), "no review recorded on build #{}", same.number);
    }

    // Only failures: allowed both ways
    let failed = run("broken", "f1", BLUE).await;
    fail(&failed, "a.png").await?;
    assert_eq!(app::domain::snapshots::of_build(failed.id).await?[0].state, "failed");
    let (refused, answer) = reject_mcp(&app, &token, &failed).await;
    assert!(!refused, "{answer}");
    let failed = run("broken-web", "f2", BLUE).await;
    fail(&failed, "a.png").await?;
    let (status, answer) = reject_web(&app, &base, &admin, &failed).await;
    assert_eq!(status, 200, "{answer}");

    // Changes: allowed both ways, and the build is rejected
    for (n, branch, commit) in [(1, "change", "x1"), (2, "change-web", "x2")] {
        let changed = run(branch, commit, BLUE).await;
        if n == 1 {
            let (refused, answer) = reject_mcp(&app, &token, &changed).await;
            assert!(!refused, "{answer}");
        } else {
            let (status, answer) = reject_web(&app, &base, &admin, &changed).await;
            assert_eq!(status, 200, "{answer}");
        }
        assert_eq!(Build::find_or_fail(changed.id).await?.review_state, "rejected");
    }
    Ok(())
}
