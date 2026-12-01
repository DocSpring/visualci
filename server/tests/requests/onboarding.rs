//! Onboarding: the setup checklist ticks itself from what happened, "How did you hear" is asked once, and requests
//! become feedback the team is emailed about.

use loco_rs::testing::prelude::*;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, Set};
use serial_test::serial;
use visualci_server::{
    app::App,
    models::{_entities::users as user_entity, builds, feedback, organizations, projects, reviews, users},
};

fn cookies(response: &axum_test::TestResponse) -> String {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .filter(|kv| !kv.ends_with('='))
        .collect::<Vec<_>>()
        .join("; ")
}

fn done(setup: &serde_json::Value) -> Vec<String> {
    setup["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["done"] == true)
        .map(|s| s["key"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
#[serial]
async fn the_setup_checklist_ticks_itself_and_can_be_closed() {
    request::<App, _, _>(|request, ctx| async move {
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let login = request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await;
        let jar = cookies(&login);
        let user = users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        let org = organizations::Model::for_user(&ctx.db, user.id).await.unwrap().remove(0);
        let url = format!("/api/ui/orgs/{}", org.slug);

        // A new account has its personal organization and a default project.
        let o: serde_json::Value = request.get(&url).add_header("cookie", jar.clone()).await.json();
        assert_eq!(done(&o["setup"]), vec!["create_project"], "{o}");
        assert_eq!(o["setup"]["next"], "connect_agent");
        assert_eq!(o["setup"]["complete"], false);

        // The GitHub App, a CI build, then an approval.
        let project = projects::Model::for_organization(&ctx.db, org.id).await.unwrap().remove(0);
        let mut p = project.clone().into_active_model();
        p.forge_installation = Set(Some("42".to_string()));
        p.update(&ctx.db).await.unwrap();
        let params: builds::CreateParams =
            serde_json::from_value(serde_json::json!({ "commit": "a", "branch": "main" })).unwrap();
        let build = builds::Model::create(&ctx.db, &project, &params).await.unwrap();
        let o: serde_json::Value = request.get(&url).add_header("cookie", jar.clone()).await.json();
        assert_eq!(done(&o["setup"]), vec!["create_project", "install_github_app", "add_to_ci"]);
        reviews::ActiveModel {
            build_id: Set(build.id),
            user_id: Set(Some(user.id)),
            action: Set("approve".to_string()),
            ..Default::default()
        }
        .insert(&ctx.db)
        .await
        .unwrap();
        let o: serde_json::Value = request.get(&url).add_header("cookie", jar.clone()).await.json();
        assert_eq!(o["setup"]["complete"], true);
        assert_eq!(o["setup"]["next"], "connect_agent", "an agent was never connected");

        // Closed, then opened again.
        let closed: serde_json::Value = request
            .post(&format!("{url}/setup"))
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "dismissed": true }))
            .await
            .json();
        assert_eq!(closed["dismissed"], true);
        let opened: serde_json::Value = request
            .post(&format!("{url}/setup"))
            .add_header("cookie", jar)
            .json(&serde_json::json!({ "dismissed": false }))
            .await
            .json();
        assert_eq!(opened["dismissed"], false);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn heard_about_is_asked_once_and_never_refuses_an_answer() {
    request::<App, _, _>(|request, ctx| async move {
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let jar = cookies(&request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await);
        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", jar.clone()).await.json();
        assert_eq!(me["heard_about_pending"], true);
        let user = users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        assert_eq!(user.signup_via.as_deref(), Some("dev"), "how they signed up, for the team's email");
        assert!(user.signup_notified_at.is_none(), "not told yet (and never in tests: no email settings)");
        assert!(me["heard_about_options"].as_array().unwrap().iter().any(|o| o["key"] == "ai_assistant"));

        // A key we don't offer is dropped, not refused.
        let r = request
            .post("/api/ui/me/heard-about")
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "source": "carrier_pigeon", "detail": "hi" }))
            .await;
        assert_eq!(r.status_code(), 200);
        let user = users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        assert!(!user.heard_about_pending && user.heard_about_source.is_none());

        let r = request
            .post("/api/ui/me/heard-about")
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "source": "ai_assistant", "detail": "Claude\nCode" }))
            .await;
        assert_eq!(r.status_code(), 200);
        let user = user_entity::Entity::find()
            .filter(user_entity::Column::Email.eq(&email))
            .one(&ctx.db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(user.heard_about_source.as_deref(), Some("ai_assistant"));
        assert_eq!(user.heard_about_detail.as_deref(), Some("Claude Code"));
        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", jar).await.json();
        assert_eq!(me["heard_about_pending"], false);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_request_becomes_feedback_for_the_team() {
    request::<App, _, _>(|request, ctx| async move {
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let jar = cookies(&request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await);
        let empty = request
            .post("/api/ui/requests")
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "text": "  " }))
            .await;
        assert_eq!(empty.status_code(), 400);
        let response = request
            .post("/api/ui/requests")
            .add_header("cookie", jar)
            .json(&serde_json::json!({ "text": "Buildkite with Cypress\nWe run 400 specs." }))
            .await;
        assert_eq!(response.status_code(), 200, "{}", response.text());
        let r: serde_json::Value = response.json();
        assert_eq!(r["email"], email.as_str());
        let user = users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        let row = feedback::Entity::find()
            .filter(feedback::feedback::Column::UserId.eq(user.id))
            .one(&ctx.db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.kind, "request");
        assert_eq!(row.title, "Buildkite with Cypress");
        assert_eq!(row.source, "user");
        assert_eq!(row.channel, "web");
    })
    .await;
}
