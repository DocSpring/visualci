//! Stripe's webhook: signed events change the organization's plan, credits and billing problems, and a repeated event
//! changes nothing more. No call reaches Stripe's API.

use hmac::{Hmac, Mac};
use loco_rs::testing::prelude::*;
use serial_test::serial;
use sha2::Sha256;
use visualci_server::{
    app::App,
    models::{_entities::users, organizations},
};

const SECRET: &str = "whsec_visualci_test";

async fn org(ctx: &loco_rs::prelude::AppContext, customer: &str) -> organizations::Model {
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
    let mut a = org.into_active_model();
    a.stripe_customer_id = Set(Some(customer.to_string()));
    a.plan = Set("team".to_string());
    a.auto_reload_packs = Set(3);
    a.update(&ctx.db).await.unwrap()
}

async fn send(request: &axum_test::TestServer, event: serde_json::Value) -> axum_test::TestResponse {
    let body = event.to_string();
    let t = chrono::Utc::now().timestamp();
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(format!("{t}.").as_bytes());
    mac.update(body.as_bytes());
    let sig = hex::encode(mac.finalize().into_bytes());
    request
        .post("/webhooks/stripe")
        .add_header("stripe-signature", format!("t={t},v1={sig}"))
        .add_header("content-type", "application/json")
        .text(body)
        .await
}

fn customer() -> String {
    format!("cus_test_{}", &uuid::Uuid::new_v4().simple().to_string()[..12])
}

#[tokio::test]
#[serial]
async fn rejects_unsigned_events() {
    request::<App, _, _>(|request, _ctx| async move {
        let response = request.post("/webhooks/stripe").add_header("stripe-signature", "t=1,v1=00").text("{}").await;
        assert_eq!(response.status_code(), 401);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_paid_reload_invoice_adds_one_pack_once() {
    request::<App, _, _>(|request, ctx| async move {
        let cus = customer();
        let o = org(&ctx, &cus).await;
        let event = serde_json::json!({
            "type": "invoice.paid",
            "data": { "object": {
                "id": "in_reload_1", "customer": cus,
                "metadata": { "organization_id": o.id.to_string(), "kind": "auto_reload" },
            }},
        });
        assert_eq!(send(&request, event.clone()).await.status_code(), 200);
        assert_eq!(send(&request, event).await.status_code(), 200);
        let o = organizations::Model::find_by_id(&ctx.db, o.id).await.unwrap();
        assert_eq!(o.credits_balance, organizations::CREDIT_PACK.credits);
        assert_eq!(o.reloads_this_month(&ctx.db).await.unwrap(), 1);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_failed_payment_shows_a_problem_and_pauses_reloads_until_the_owner_saves_the_limit() {
    request::<App, _, _>(|request, ctx| async move {
        let cus = customer();
        let o = org(&ctx, &cus).await;
        // Found by customer: subscription invoices carry no VisualCI metadata of their own.
        let failed = serde_json::json!({
            "type": "invoice.payment_failed",
            "data": { "object": { "id": "in_sub_1", "number": "ABC-0001", "customer": cus, "metadata": {} } },
        });
        assert_eq!(send(&request, failed).await.status_code(), 200);
        let after = organizations::Model::find_by_id(&ctx.db, o.id).await.unwrap();
        assert!(after.billing_problem.as_deref().unwrap().contains("ABC-0001"), "{:?}", after.billing_problem);
        assert!(after.reloads_paused_at.is_some());
        assert_eq!(
            visualci_server::billing::auto_reload(&ctx, o.id).await.unwrap(),
            visualci_server::billing::Reload::Paused
        );
        let usage = after.usage(&ctx.db).await.unwrap();
        assert_eq!(usage["reloads_paused"], true);

        // A later paid invoice ends the problem; reloads wait for the owner.
        let paid = serde_json::json!({
            "type": "invoice.paid",
            "data": { "object": { "id": "in_sub_2", "customer": cus, "metadata": {} } },
        });
        assert_eq!(send(&request, paid).await.status_code(), 200);
        let after = organizations::Model::find_by_id(&ctx.db, o.id).await.unwrap();
        assert!(after.billing_problem.is_none());
        assert!(after.reloads_paused_at.is_some());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn subscription_status_changes_follow_the_plan() {
    request::<App, _, _>(|request, ctx| async move {
        let cus = customer();
        let o = org(&ctx, &cus).await;
        let sub = |status: &str| {
            serde_json::json!({
                "type": "customer.subscription.updated",
                "data": { "object": {
                    "id": "sub_1", "customer": cus, "status": status,
                    "metadata": { "organization_id": o.id.to_string() },
                }},
            })
        };
        send(&request, sub("past_due")).await;
        let after = organizations::Model::find_by_id(&ctx.db, o.id).await.unwrap();
        assert_eq!(after.plan, "team");
        assert!(after.billing_problem.is_some());

        let deleted = serde_json::json!({
            "type": "customer.subscription.deleted",
            "data": { "object": { "id": "sub_1", "customer": cus, "metadata": { "organization_id": o.id.to_string() } } },
        });
        send(&request, deleted).await;
        let after = organizations::Model::find_by_id(&ctx.db, o.id).await.unwrap();
        assert_eq!(after.plan, "free");
        assert!(after.stripe_subscription_id.is_none());
        assert_eq!(after.stripe_customer_id.as_deref(), Some(cus.as_str()));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn events_for_other_customers_are_ignored() {
    request::<App, _, _>(|request, _ctx| async move {
        let event = serde_json::json!({
            "type": "invoice.paid",
            "data": { "object": { "id": "in_x", "customer": "cus_someone_else", "metadata": {} } },
        });
        let response = send(&request, event).await;
        assert_eq!(response.status_code(), 200);
        assert!(response.text().contains("ignored"));
    })
    .await;
}
