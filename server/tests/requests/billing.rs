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

/// Stripe sends events in any order and retries them for days: an event older than the last one applied changes
/// nothing (a late "active" can't undo a cancellation), and events about another subscription than the
/// organization's own don't touch its plan; a second Team subscription is shown as a problem instead.
#[tokio::test]
#[serial]
async fn subscription_events_apply_in_order_and_only_for_the_organizations_subscription() {
    request::<App, _, _>(|request, ctx| async move {
        let cus = customer();
        let o = org(&ctx, &cus).await;
        let meta = serde_json::json!({ "organization_id": o.id.to_string() });
        let event = |kind: &str, created: i64, object: serde_json::Value| {
            serde_json::json!({ "type": kind, "created": created, "data": { "object": object } })
        };
        let started = event(
            "checkout.session.completed",
            100,
            serde_json::json!({ "mode": "subscription", "customer": cus, "subscription": "sub_a", "metadata": meta }),
        );
        assert_eq!(send(&request, started).await.status_code(), 200);
        let plan = || async { organizations::Model::find_by_id(&ctx.db, o.id).await.unwrap() };
        assert_eq!(plan().await.stripe_subscription_id.as_deref(), Some("sub_a"));

        // Cancelled at 300; the "active" from 200 arrives afterwards and changes nothing.
        let deleted = event("customer.subscription.deleted", 300, serde_json::json!({ "id": "sub_a", "customer": cus, "metadata": meta }));
        send(&request, deleted).await;
        let late = event(
            "customer.subscription.updated",
            200,
            serde_json::json!({ "id": "sub_a", "customer": cus, "status": "active", "metadata": meta }),
        );
        send(&request, late).await;
        assert_eq!(plan().await.plan, "free", "the late 'active' didn't bring Team back");

        // A new subscription, then a second one from another checkout: the first stays, and it's a problem.
        let again = event(
            "checkout.session.completed",
            400,
            serde_json::json!({ "mode": "subscription", "customer": cus, "subscription": "sub_b", "metadata": meta }),
        );
        send(&request, again).await;
        let second = event(
            "checkout.session.completed",
            500,
            serde_json::json!({ "mode": "subscription", "customer": cus, "subscription": "sub_c", "metadata": meta }),
        );
        send(&request, second).await;
        let now = plan().await;
        assert_eq!((now.plan.as_str(), now.stripe_subscription_id.as_deref()), ("team", Some("sub_b")));
        assert!(now.billing_problem.as_deref().is_some_and(|p| p.contains("two Team subscriptions")), "{now:?}");
        // Cancelling the second leaves the organization on the first.
        let cancel_c = event("customer.subscription.deleted", 600, serde_json::json!({ "id": "sub_c", "customer": cus, "metadata": meta }));
        send(&request, cancel_c).await;
        assert_eq!(plan().await.plan, "team");
    })
    .await;
}

/// A pack's credits are added once even when two callers race (the reload and its `invoice.paid` webhook).
#[tokio::test]
#[serial]
async fn a_pack_is_credited_once_when_two_callers_race() {
    request::<App, _, _>(|_request, ctx| async move {
        let o = org(&ctx, &customer()).await;
        let reference = format!("auto-reload: in_{}", uuid::Uuid::new_v4().simple());
        let (a, b) = tokio::join!(
            organizations::Model::add_purchased_credits(&ctx.db, o.id, 500_000, &reference),
            organizations::Model::add_purchased_credits(&ctx.db, o.id, 500_000, &reference),
        );
        assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|added| **added).count(), 1);
        let after = organizations::Model::find_by_id(&ctx.db, o.id).await.unwrap();
        assert_eq!(after.credits_balance - o.credits_balance, 500_000);
    })
    .await;
}
