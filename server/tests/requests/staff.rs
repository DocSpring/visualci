//! Staff (members of a Staff-plan organization) read customers' feedback; everyone else gets a 404.

use loco_rs::testing::prelude::*;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serial_test::serial;
use visualci_server::{
    app::App,
    models::{feedback, organizations, users},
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

#[tokio::test]
#[serial]
async fn only_staff_read_feedback() {
    request::<App, _, _>(|request, ctx| async move {
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let login = request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await;
        assert_eq!(login.status_code(), 200, "{}", login.text());
        let jar = cookies(&login);
        let user = users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        let report: feedback::Report = serde_json::from_value(serde_json::json!({
            "title": "Snapshots take long", "kind": "confusing", "description": "Why is upload slow?", "tool": "upload_snapshots",
        }))
        .unwrap();
        let sender =
            feedback::Sender { user_id: Some(user.id), project_id: None, account: format!("user:{}", user.id), channel: "mcp", client: None };
        feedback::record(&ctx.db, sender, report).await.unwrap();

        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", jar.clone()).await.json();
        assert_eq!(me["staff"], false);
        let denied = request.get("/api/ui/staff/feedback").add_header("cookie", jar.clone()).await;
        assert_eq!(denied.status_code(), 404);

        let org = organizations::Model::for_user(&ctx.db, user.id).await.unwrap().remove(0);
        let mut a = org.into_active_model();
        a.plan = Set("staff".to_string());
        a.update(&ctx.db).await.unwrap();

        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", jar.clone()).await.json();
        assert_eq!(me["staff"], true);
        let list: serde_json::Value = request.get("/api/ui/staff/feedback").add_header("cookie", jar).await.json();
        let first = &list["feedback"][0];
        assert_eq!(first["title"], "Snapshots take long", "{list}");
        assert_eq!(first["user"]["email"], email.as_str());
        assert_eq!(first["tool"], "upload_snapshots");
        assert!(first["notified_at"].is_null(), "no email settings in tests, so nothing was sent");
    })
    .await;
}
