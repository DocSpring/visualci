//! Transactional emails (sc-8629): the outbox sends each email once per event and period, low-credit warnings at 80%
//! and 95%, people's preferences, the billing email, and the staff preview. Nothing reaches Postmark: tests have no
//! email settings, so emails stay queued.

use loco_rs::prelude::*;
use loco_rs::testing::prelude::request;
use serial_test::serial;
use visualci_server::{
    app::App,
    models::{organizations, users},
    notify,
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

/// An organization's emails, apart from the welcome email (which links to it).
async fn emails(db: &DatabaseConnection, org_id: i64) -> Vec<(String, String, String)> {
    db.query_all_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DbBackend::Postgres,
        "SELECT kind, recipient, data::TEXT AS data FROM emails WHERE organization_id = $1 AND kind <> 'welcome' \
         ORDER BY id",
        [org_id.into()],
    ))
    .await
    .unwrap()
    .iter()
    .map(|r| (r.try_get("", "kind").unwrap(), r.try_get("", "recipient").unwrap(), r.try_get("", "data").unwrap()))
    .collect()
}

#[tokio::test]
#[serial]
async fn low_credit_warnings_go_once_each_to_the_admins_or_the_billing_email() {
    request::<App, _, _>(|request, ctx| async move {
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let jar = cookies(&request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await);
        let user = users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        let org = organizations::Model::for_user(&ctx.db, user.id).await.unwrap().remove(0);
        let welcome: i64 = ctx
            .db
            .query_one_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "SELECT COUNT(*) AS n FROM emails WHERE user_id = $1 AND kind = 'welcome'",
                [user.id.into()],
            ))
            .await
            .unwrap()
            .unwrap()
            .try_get("", "n")
            .unwrap();
        assert_eq!(welcome, 1, "a new account gets the welcome email");

        // Free: 25,000 credits. 82% used: the 80% warning, once.
        organizations::Model::spend(&ctx.db, org.id, 20_500, "build", None, None).await.unwrap();
        notify::after_spend(&ctx, org.id).await;
        notify::after_spend(&ctx, org.id).await;
        let sent = emails(&ctx.db, org.id).await;
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!((sent[0].0.as_str(), sent[0].1.as_str()), ("credits_low", email.as_str()));
        assert!(sent[0].2.contains("\"percent\": 80"), "{}", sent[0].2);

        // 96%: the 95% warning, to the billing email now that there is one.
        let set = request
            .put(&format!("/api/ui/orgs/{}/billing-email", org.slug))
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "billing_email": "Billing@Example.com" }))
            .await;
        assert_eq!(set.status_code(), 200);
        organizations::Model::spend(&ctx.db, org.id, 3_500, "build", None, None).await.unwrap();
        notify::after_spend(&ctx, org.id).await;
        let sent = emails(&ctx.db, org.id).await;
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(sent[1].1, "billing@example.com");
        assert!(sent[1].2.contains("\"percent\": 95"));

        // Without a billing email, an admin who turned low-credit emails off isn't sent one.
        request
            .put(&format!("/api/ui/orgs/{}/billing-email", org.slug))
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "billing_email": "" }))
            .await;
        let off = request
            .patch("/api/ui/me/notifications")
            .add_header("cookie", jar.clone())
            .json(&serde_json::json!({ "low_credits": false }))
            .await;
        assert_eq!(off.json::<serde_json::Value>()["low_credits"], false);
        let org = organizations::Model::find_by_id(&ctx.db, org.id).await.unwrap();
        let kind = notify::Kind::CreditsLow {
            pool: false,
            percent: 80,
            left: 1,
            total: 2,
            renews: "1 January".into(),
            next: String::new(),
        };
        assert_eq!(notify::queue_db(&ctx.db, &kind, notify::To::Billing(&org), None, "test:off").await.unwrap(), 0);
        // Out of credits can't be turned off.
        let out = notify::Kind::OutOfCredits { plan: "Free".into(), renews: "1 January".into(), packs: false };
        assert_eq!(notify::queue_db(&ctx.db, &out, notify::To::Billing(&org), None, "test:out").await.unwrap(), 1);
        assert_eq!(notify::queue_db(&ctx.db, &out, notify::To::Billing(&org), None, "test:out").await.unwrap(), 0);

        // The staff preview is for staff.
        assert_eq!(request.get("/api/ui/staff/emails").add_header("cookie", jar).await.status_code(), 404);
        let status: serde_json::Value = request.get("/status").await.json();
        assert!(status.get("oldest_unsent_email_seconds").is_some());
    })
    .await;
}
