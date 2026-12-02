//! Stripe's webhook: signed events only; a subscription moves the organization to Team and back; a paid pack is
//! credited once; an older subscription event never undoes a newer one.

use app::billing::webhook::verify_signature;
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::Sha256;

const SECRET: &str = "whsec_test";

fn stripe() -> Application {
    app::testing::configure().with_env("STRIPE_WEBHOOK_SECRET", SECRET).create()
}

fn signed(body: &str, t: i64) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(format!("{t}.{body}").as_bytes());
    format!("t={t},v1={}", hex::encode(mac.finalize().into_bytes()))
}

async fn org() -> laravel::Result<i64> {
    Ok(db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .expect("an id"))
}

async fn post(app: &Application, event: serde_json::Value) -> TestResponse {
    let body = event.to_string();
    let now = laravel::now().timestamp().as_second();
    app.post("/webhooks/stripe")
        .header("stripe-signature", signed(&body, now))
        .header("content-type", "application/json")
        .body(body)
        .await
}

#[test]
fn signatures_are_checked_with_their_time() {
    let sig = signed("{}", 1_000);
    assert!(verify_signature(SECRET, &sig, b"{}", 1_100));
    assert!(!verify_signature(SECRET, &sig, b"{}", 1_000 + 301), "too old");
    assert!(!verify_signature(SECRET, &sig, b"{ }", 1_100), "another body");
    assert!(!verify_signature("whsec_other", &sig, b"{}", 1_100));
}

#[laravel::test(app = stripe)]
async fn an_unsigned_event_is_refused(app: Application) {
    app.post("/webhooks/stripe").header("stripe-signature", "t=1,v1=00").body("{}").await.assert_status(401);
}

#[laravel::test(app = stripe)]
async fn subscriptions_move_the_plan_and_older_events_change_nothing(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let meta = json!({ "organization_id": org.to_string() });
    post(
        &app,
        json!({ "type": "checkout.session.completed", "created": 100, "data": { "object": {
        "mode": "subscription", "subscription": "sub_1", "customer": "cus_1", "metadata": meta } } }),
    )
    .await
    .assert_ok();
    let plan = || async { db::query!("SELECT plan FROM organizations WHERE id = {org}").scalar::<String>().await };
    assert_eq!(plan().await?.as_deref(), Some("team"));
    post(
        &app,
        json!({ "type": "customer.subscription.deleted", "created": 300, "data": { "object": {
        "id": "sub_1", "customer": "cus_1" } } }),
    )
    .await
    .assert_ok();
    assert_eq!(plan().await?.as_deref(), Some("free"));
    // A late "active" from before the cancellation changes nothing
    post(
        &app,
        json!({ "type": "customer.subscription.updated", "created": 200, "data": { "object": {
        "id": "sub_1", "customer": "cus_1", "status": "active" } } }),
    )
    .await
    .assert_ok()
    .assert_json_path("ignored", "another subscription, or an older event");
    assert_eq!(plan().await?.as_deref(), Some("free"));
    Ok(())
}

#[laravel::test(app = stripe)]
async fn a_paid_pack_is_credited_once(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let event = json!({ "type": "checkout.session.completed", "created": 100, "data": { "object": {
        "id": "cs_1", "mode": "payment", "payment_status": "paid",
        "metadata": { "organization_id": org.to_string(), "kind": "credit_pack", "packs": "2" } } } });
    post(&app, event.clone()).await.assert_ok();
    post(&app, event).await.assert_ok();
    let balance: Option<i64> =
        db::query!("SELECT credits_balance FROM organizations WHERE id = {org}").scalar().await?;
    assert_eq!(balance, Some(2 * app::billing::CREDIT_PACK.credits), "Stripe's retry adds nothing");
    Ok(())
}
