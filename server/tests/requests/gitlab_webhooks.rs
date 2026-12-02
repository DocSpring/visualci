//! GitLab's project webhooks (`/webhooks/gitlab/<project>`): each linked project's hook has its own URL and secret,
//! derived from the server's key (`secrets::webhook_secret`). A delivery with that secret, naming the project's own
//! repository, records that the hook works and acts on the event for that project only (a merged merge request
//! records its approvals on the target branch); any other token, or another repository, is refused. Projects in
//! different organizations may link the same repository: one's secret never reaches the other.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::{
    app::App,
    models::{_entities::users, organizations, projects},
    secrets,
    settings::Settings,
};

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
    a.forge = Set(Some("gitlab".to_string()));
    a.repository_url = Set(Some(format!("https://gitlab.com/acme/{slug}/app")));
    a.forge_installation = Set(Some("bot".to_string()));
    a.update(&ctx.db).await.unwrap()
}

fn merged(project: &projects::Model) -> serde_json::Value {
    serde_json::json!({
        "object_kind": "merge_request",
        "project": { "web_url": project.repository_url },
        "object_attributes": { "action": "merge", "source_branch": "feat", "target_branch": "main",
            "merge_commit_sha": "abc123", "squash_commit_sha": null },
    })
}

async fn send(
    request: &axum_test::TestServer,
    project: &projects::Model,
    token: &str,
    body: &serde_json::Value,
) -> axum_test::TestResponse {
    request
        .post(&format!("/webhooks/gitlab/{}", project.pid))
        .add_header("x-gitlab-event", "Merge Request Hook")
        .add_header("x-gitlab-token", token)
        .add_header("content-type", "application/json")
        .text(body.to_string())
        .await
}

#[tokio::test]
#[serial]
async fn a_projects_own_secret_is_the_only_one_accepted() {
    request::<App, _, _>(|request, ctx| async move {
        let settings = Settings::from_context(&ctx).unwrap();
        let p = linked_project(&ctx).await;
        let other = linked_project(&ctx).await;
        let secret = secrets::webhook_secret(&settings, &p.pid).unwrap();
        assert_ne!(Some(&secret), secrets::webhook_secret(&settings, &other.pid).as_ref(), "a secret per project");

        // Another project's secret, a wrong one, or none: refused, and nothing is recorded.
        let theirs = secrets::webhook_secret(&settings, &other.pid).unwrap();
        for token in [theirs.as_str(), "wrong", ""] {
            assert_eq!(send(&request, &p, token, &merged(&p)).await.status_code(), 401, "{token:?}");
        }
        assert!(projects::Model::find_by_id(&ctx.db, p.id).await.unwrap().forge_webhook_at.is_none());

        // Its own: accepted, the merge is handled, and the project page can say the hook works.
        let ok = send(&request, &p, &secret, &merged(&p)).await;
        assert_eq!(ok.status_code(), 200, "{}", ok.text());
        assert_eq!(ok.json::<serde_json::Value>()["recorded"], 0);
        assert!(projects::Model::find_by_id(&ctx.db, p.id).await.unwrap().forge_webhook_at.is_some());

        // Another repository than the project's: refused.
        let mut unknown = merged(&p);
        unknown["project"]["web_url"] = serde_json::json!("https://gitlab.com/someone/else");
        assert_eq!(send(&request, &p, &secret, &unknown).await.status_code(), 401);

        // Another organization's project linking the same repository: its secret works only at its own URL, so its
        // admins (who see it) can't send events to this project.
        {
            use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
            let mut twin = linked_project(&ctx).await.into_active_model();
            twin.repository_url = Set(p.repository_url.clone());
            let twin = twin.update(&ctx.db).await.unwrap();
            let twins = secrets::webhook_secret(&settings, &twin.pid).unwrap();
            assert_eq!(send(&request, &p, &twins, &merged(&p)).await.status_code(), 401);
            assert_eq!(send(&request, &twin, &twins, &merged(&p)).await.status_code(), 200);
        }

        // The shared path is gone.
        let old = request
            .post("/webhooks/gitlab")
            .add_header("x-gitlab-event", "Merge Request Hook")
            .add_header("x-gitlab-token", secret.as_str())
            .add_header("content-type", "application/json")
            .text(merged(&p).to_string())
            .await;
        assert!(old.status_code().is_client_error(), "{}", old.status_code());
    })
    .await;
}
