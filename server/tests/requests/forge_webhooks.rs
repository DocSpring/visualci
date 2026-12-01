//! GitHub's webhook (`/webhooks/github`): signed deliveries keep projects' installations in step with the app, a
//! merged pull request records its approvals on the base branch, membership events recheck the people they name, and a
//! repository made private makes its projects private at once.

use hmac::{Hmac, Mac};
use loco_rs::testing::prelude::*;
use serial_test::serial;
use sha2::Sha256;
use visualci_server::{
    app::App,
    models::{_entities::users, organizations, projects},
};

async fn send(request: &axum_test::TestServer, event: &str, body: serde_json::Value) -> axum_test::TestResponse {
    let body = body.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(b"github_webhook_test").unwrap();
    mac.update(body.as_bytes());
    request
        .post("/webhooks/github")
        .add_header("x-github-event", event)
        .add_header("x-hub-signature-256", format!("sha256={}", hex::encode(mac.finalize().into_bytes())))
        .add_header("content-type", "application/json")
        .text(body)
        .await
}

async fn linked_project(ctx: &loco_rs::prelude::AppContext) -> projects::Model {
    use loco_rs::prelude::*;
    let user = users::ActiveModel {
        pid: Set(Uuid::new_v4()),
        email: Set(format!("{}@example.com", Uuid::new_v4())),
        password: Set(String::new()),
        api_key: Set(format!("lo-{}", Uuid::new_v4())),
        name: Set("owner".to_string()),
        ..Default::default()
    }
    .insert(&ctx.db)
    .await
    .unwrap();
    let slug = format!("org-{}", &Uuid::new_v4().to_string()[..8]);
    let org = organizations::Model::create_with_admin(&ctx.db, &slug, "Org", user.id).await.unwrap();
    let project = projects::Model::create(&ctx.db, org.id, "web", "Web").await.unwrap();
    let mut a = project.into_active_model();
    a.forge = Set(Some("github".to_string()));
    a.repository_url = Set(Some(format!("https://github.com/Acme/{slug}")));
    a.forge_installation = Set(Some("5".to_string()));
    a.update(&ctx.db).await.unwrap()
}

async fn installation_of(ctx: &loco_rs::prelude::AppContext, id: i64) -> Option<String> {
    projects::Model::find_by_id(&ctx.db, id).await.unwrap().forge_installation
}

fn full_name(p: &projects::Model) -> String {
    p.repository_url.clone().unwrap().trim_start_matches("https://github.com/").to_string()
}

#[tokio::test]
#[serial]
async fn rejects_unsigned_deliveries() {
    request::<App, _, _>(|request, _ctx| async move {
        let response = request
            .post("/webhooks/github")
            .add_header("x-github-event", "ping")
            .add_header("x-hub-signature-256", "sha256=00")
            .text("{}")
            .await;
        assert_eq!(response.status_code(), 401);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn projects_follow_the_apps_installation_on_their_repository() {
    request::<App, _, _>(|request, ctx| async move {
        let p = linked_project(&ctx).await;
        let repo = serde_json::json!([{ "full_name": full_name(&p).to_lowercase() }]);

        // Removed from another installation: nothing changes.
        send(
            &request,
            "installation_repositories",
            serde_json::json!({
                "action": "removed", "installation": { "id": 9 }, "repositories_removed": repo,
            }),
        )
        .await;
        assert_eq!(installation_of(&ctx, p.id).await, Some("5".to_string()));

        send(
            &request,
            "installation_repositories",
            serde_json::json!({
                "action": "removed", "installation": { "id": 5 }, "repositories_removed": repo,
            }),
        )
        .await;
        assert_eq!(installation_of(&ctx, p.id).await, None);

        send(
            &request,
            "installation_repositories",
            serde_json::json!({
                "action": "added", "installation": { "id": 7 }, "repositories_added": repo,
            }),
        )
        .await;
        assert_eq!(installation_of(&ctx, p.id).await, Some("7".to_string()));

        send(
            &request,
            "installation",
            serde_json::json!({
                "action": "deleted", "installation": { "id": 7 }, "repositories": repo,
            }),
        )
        .await;
        assert_eq!(installation_of(&ctx, p.id).await, None);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_merged_pull_request_is_recorded_and_a_closed_one_ignored() {
    request::<App, _, _>(|request, ctx| async move {
        let p = linked_project(&ctx).await;
        let pr = |merged: bool| {
            serde_json::json!({
                "action": "closed",
                "repository": { "full_name": full_name(&p) },
                "pull_request": {
                    "merged": merged, "merge_commit_sha": "abc123",
                    "head": { "ref": "feature" }, "base": { "ref": "main" },
                },
            })
        };
        let merged = send(&request, "pull_request", pr(true)).await;
        assert_eq!(merged.status_code(), 200);
        assert_eq!(merged.json::<serde_json::Value>()["recorded"], 0, "nothing approved on the branch yet");
        let closed = send(&request, "pull_request", pr(false)).await;
        assert_eq!(closed.json::<serde_json::Value>()["ignored"], true);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn membership_events_recheck_the_people_they_name_and_other_forges_404() {
    request::<App, _, _>(|request, _ctx| async move {
        // Nobody with this GitHub identity has signed in: nothing to recheck.
        let r = send(&request, "member", serde_json::json!({ "action": "removed", "member": { "id": 424242 } })).await;
        assert_eq!(r.status_code(), 200);
        assert_eq!(r.json::<serde_json::Value>()["rechecking"], 0);
        let r = send(&request, "push", serde_json::json!({})).await;
        assert_eq!(r.json::<serde_json::Value>()["ignored"], true);
        let r = request.post("/webhooks/bitbucket").text("{}").await;
        assert_eq!(r.status_code(), 404);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_repository_made_private_makes_its_projects_private() {
    request::<App, _, _>(|request, ctx| async move {
        use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
        let project = linked_project(&ctx).await;
        let mut a = project.into_active_model();
        a.public = Set(true);
        a.repository_public = Set(true);
        a.open_source = Set(true);
        let project = a.update(&ctx.db).await.unwrap();
        let body = serde_json::json!({
            "action": "privatized",
            "installation": { "id": 5 },
            "repository": { "full_name": full_name(&project), "private": true },
        });
        let res = send(&request, "repository", body).await;
        assert_eq!(res.status_code(), 200, "{}", res.text());
        let after = projects::Model::find_by_id(&ctx.db, project.id).await.unwrap();
        assert!(!after.public && !after.repository_public && !after.open_source);
        assert_eq!(
            after.notice.as_deref(),
            Some("The repository for web is private now, so its builds are no longer public.")
        );
    })
    .await;
}
