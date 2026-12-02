//! GitHub's webhook: signed deliveries only; merges and closed branches go to the domain once per linked project (by
//! GitHub's repository ID, else URL); installations attach to and detach from linked projects; membership changes
//! queue a recheck of the people they name.

use app::forge::events::{BranchClosed, PullRequestMerged};
use app::forge::webhooks::RecheckAccess;
use app::models::User;
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::Sha256;

const SECRET: &str = "github-webhook-test";

fn github() -> Application {
    app::testing::configure().with_env("GITHUB_WEBHOOK_SECRET", SECRET).create()
}

async fn deliver(app: &Application, kind: &str, event: serde_json::Value) -> TestResponse {
    let body = event.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    let signature = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    app.post("/webhooks/github")
        .header("x-github-event", kind)
        .header("x-github-delivery", "d-1")
        .header("x-hub-signature-256", signature)
        .header("content-type", "application/json")
        .body(body)
        .await
}

/// Two organizations' projects linking acme/web: one by GitHub's repository ID, one by URL only.
async fn linked() -> laravel::Result<(i64, i64, i64)> {
    let mut ids = Vec::new();
    for (slug, repository_id) in [("acme", Some("42")), ("other", None)] {
        let org: i64 = db::query!(
            "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
             VALUES (gen_random_uuid(), {slug}, {slug}, now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        let project: i64 = db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
               forge_installation, created_at, updated_at) \
             VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'github', 'https://github.com/acme/web', {repository_id}, \
               '7', now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        ids.push((org, project));
    }
    Ok((ids[0].0, ids[0].1, ids[1].1))
}

fn repository() -> serde_json::Value {
    json!({ "id": 42, "full_name": "acme/web" })
}

#[laravel::test(app = github)]
async fn an_unsigned_delivery_is_refused(app: Application) {
    app.post("/webhooks/github")
        .header("x-github-event", "ping")
        .header("x-hub-signature-256", "sha256=00")
        .json(json!({}))
        .await
        .assert_status(401);
}

#[laravel::test(app = github)]
async fn a_merge_and_a_deleted_branch_reach_each_linked_project(app: Application) -> laravel::Result<()> {
    let (_, by_id, by_url) = linked().await?;
    let events = laravel::event::fake();
    let merged = json!({
        "action": "closed", "repository": repository(),
        "pull_request": { "merged": true, "merge_commit_sha": "abc123", "base": { "ref": "main" },
          "head": { "ref": "feature", "repo": { "full_name": "acme/web" } } },
    });
    deliver(&app, "pull_request", merged).await.assert_ok().assert_json_path("dispatched", 2);
    events.assert_dispatched_times::<PullRequestMerged>(2);
    events.assert_dispatched_where::<PullRequestMerged>(|e| {
        e.project_id == by_id && e.head == "feature" && e.base == "main" && e.merge_commit == "abc123"
    });
    events.assert_dispatched_where::<PullRequestMerged>(|e| e.project_id == by_url);

    // A fork's branch goes by its label
    let fork = json!({
        "action": "closed", "repository": repository(),
        "pull_request": { "merged": false, "head": { "ref": "main", "label": "octocat:main",
          "repo": { "full_name": "octocat/web" } } },
    });
    deliver(&app, "pull_request", fork).await.assert_ok();
    events.assert_dispatched_where::<BranchClosed>(|e| e.branch == "octocat:main" && e.why == "pull_request");
    let deleted = json!({ "ref": "old", "ref_type": "branch", "repository": repository() });
    deliver(&app, "delete", deleted).await.assert_ok();
    events.assert_dispatched_where::<BranchClosed>(|e| e.branch == "old" && e.why == "branch_deleted");
    Ok(())
}

#[laravel::test(app = github)]
async fn installations_attach_and_detach_and_membership_changes_recheck(app: Application) -> laravel::Result<()> {
    let (org, by_id, _) = linked().await?;
    let jobs = laravel::queue::fake();
    let installation = |id: i64| async move {
        db::query!("SELECT forge_installation FROM projects WHERE id = {id}").scalar::<Option<String>>().await
    };
    // Removing another installation leaves the project's own alone
    let other = json!({ "action": "deleted", "installation": { "id": 9 }, "repositories": [repository()] });
    deliver(&app, "installation", other).await.assert_ok().assert_json_path("unlinked", 0);
    assert_eq!(installation(by_id).await?.flatten().as_deref(), Some("7"));
    let removed = json!({ "action": "removed", "installation": { "id": 7 }, "repositories_removed": [repository()] });
    deliver(&app, "installation_repositories", removed).await.assert_ok().assert_json_path("unlinked", 2);
    assert_eq!(installation(by_id).await?.flatten(), None);
    let added = json!({ "action": "added", "installation": { "id": 8 }, "repositories_added": [repository()] });
    deliver(&app, "installation_repositories", added).await.assert_ok().assert_json_path("linked", 2);
    assert_eq!(installation(by_id).await?.flatten().as_deref(), Some("8"));

    // A collaborator changed: the person with that GitHub ID is rechecked
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {ada_id}, 'member', 'github', now(), now())"
    )
    .insert()
    .await?;
    let member = json!({ "action": "removed", "member": { "id": 1001 }, "repository": repository() });
    deliver(&app, "member", member).await.assert_ok().assert_json_path("rechecking", 1);
    assert!(jobs.pushed::<RecheckAccess>().iter().any(|j| j.job().user_ids == vec![ada_id]));
    Ok(())
}
