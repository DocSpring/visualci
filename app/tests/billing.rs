//! Stripe's webhook: signed events only; a subscription moves the organization to Team and back; a paid pack is
//! credited once; an older subscription event never undoes a newer one.

use app::billing::webhook::verify_signature;
use app::models::User;
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::Sha256;

const SECRET: &str = "whsec_test";

fn stripe() -> Application {
    app::testing::configure().with_env("VISUALCI_STRIPE_WEBHOOK_SECRET", SECRET).create()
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
    .assert_json_path("ignored", "an older event");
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

fn with_stripe_key() -> Application {
    app::testing::configure()
        .with_envs([("VISUALCI_STRIPE_SECRET_KEY", "sk_test_x"), ("VISUALCI_APP_URL", "https://app.visualci.test")])
        .create()
}

async fn member(org: i64, email: &str, role: &str) -> laravel::Result<User> {
    let user = create!(User { pid: laravel::str::uuid7(), name: "Someone", email: email, staff: false }).await?;
    let id = user.id;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {id}, {role}, 'created', now(), now())"
    )
    .insert()
    .await?;
    Ok(user)
}

#[laravel::test(app = with_stripe_key)]
async fn only_admins_check_out_and_get_a_stripe_url(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let admin = member(org, "admin@example.com", "admin").await?;
    let reader = member(org, "reader@example.com", "member").await?;
    let outsider =
        create!(User { pid: laravel::str::uuid7(), name: "Out", email: "out@example.com", staff: false }).await?;
    // Every Stripe call answers with an object that has an ID, a URL and an empty list
    let _stripe = client::fake()
        .with("api.stripe.com/*", json!({ "id": "cs_1", "url": "https://checkout.stripe.test/cs_1", "data": [] }));
    app.get("/api/ui/billing/plans").await.assert_ok().assert_json_path("stripe_enabled", true);
    let checkout = |user: &User| {
        app.post("/api/ui/orgs/acme/billing/checkout")
            .acting_as(user)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "plan": "team" }))
    };
    checkout(&outsider).await.assert_status(404);
    checkout(&reader).await.assert_status(403);
    checkout(&admin).await.assert_ok().assert_json_path("url", "https://checkout.stripe.test/cs_1");
    let customer: Option<String> = db::query!("SELECT stripe_customer_id FROM organizations WHERE id = {org}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    assert_eq!(customer.as_deref(), Some("cs_1"), "the Stripe customer is kept on the organization");
    Ok(())
}

#[test]
fn production_never_runs_on_a_test_key() {
    let stripe =
        |key: &str| app::config::Stripe { secret_key: Some(key.into()), webhook_secret: Some("whsec_x".into()) };
    assert!(app::billing::check(&stripe("sk_test_x"), true).is_err());
    assert!(app::billing::check(&stripe("rk_test_x"), true).is_err());
    assert!(app::billing::check(&stripe("rk_live_x"), true).is_ok());
    assert!(app::billing::check(&stripe("sk_test_x"), false).is_ok());
    // Unset, production doesn't start at all (tests/hosts.rs): there's no key to check
    let unset = app::config::Stripe { secret_key: None, webhook_secret: None };
    assert!(app::billing::check(&unset, false).is_ok());
}

fn stripe_test_key() -> Application {
    app::testing::configure()
        .with_envs([("VISUALCI_STRIPE_WEBHOOK_SECRET", SECRET), ("VISUALCI_STRIPE_SECRET_KEY", "sk_test_x")])
        .create()
}

#[laravel::test(app = stripe_test_key)]
async fn an_event_from_the_other_mode_is_refused(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let event = |livemode: bool| {
        json!({
            "type": "customer.subscription.deleted", "created": 1_800_000_000, "livemode": livemode,
            "data": { "object": { "id": "sub_1", "metadata": { "organization_id": org.to_string() } } },
        })
    };
    post(&app, event(true)).await.assert_status(400);
    post(&app, event(false)).await.assert_ok();
    Ok(())
}

#[laravel::test(app = stripe)]
async fn a_paid_invoice_keeps_the_two_subscriptions_notice(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let notice = "This organization has two Team subscriptions. Cancel one in Manage billing.";
    db::query!("UPDATE organizations SET billing_problem = {notice} WHERE id = {org}").update().await?;
    let paid = json!({
        "type": "invoice.paid", "created": 1_800_000_000,
        "data": { "object": { "id": "in_1", "metadata": { "organization_id": org.to_string() } } },
    });
    post(&app, paid.clone()).await.assert_ok();
    let problem: Option<String> = db::query!("SELECT billing_problem FROM organizations WHERE id = {org}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    assert_eq!(problem.as_deref(), Some(notice));
    let failed = "Payment for INV-1 failed.";
    db::query!("UPDATE organizations SET billing_problem = {failed} WHERE id = {org}").update().await?;
    post(&app, paid).await.assert_ok();
    let problem: Option<String> = db::query!("SELECT billing_problem FROM organizations WHERE id = {org}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    assert_eq!(problem, None);
    Ok(())
}

#[laravel::test(app = stripe)]
async fn a_subscription_that_stops_paying_moves_to_free_and_paying_brings_team_back(
    app: Application,
) -> laravel::Result<()> {
    let org = org().await?;
    let meta = json!({ "organization_id": org.to_string() });
    let event = |created: i64, status: &str| {
        json!({ "type": "customer.subscription.updated", "created": created, "data": { "object": {
            "id": "sub_1", "customer": "cus_1", "status": status, "metadata": meta } } })
    };
    let plan = || async { db::query!("SELECT plan FROM organizations WHERE id = {org}").scalar::<String>().await };
    post(&app, event(100, "active")).await.assert_ok();
    assert_eq!(plan().await?.as_deref(), Some("team"));
    // Stripe still retrying: Team stays, with a notice.
    post(&app, event(200, "past_due")).await.assert_ok();
    assert_eq!(plan().await?.as_deref(), Some("team"));
    // Retries over: Free, with the subscription kept so paying the invoice brings Team back.
    post(&app, event(300, "unpaid")).await.assert_ok();
    assert_eq!(plan().await?.as_deref(), Some("free"));
    let subscription = || async {
        db::query!("SELECT stripe_subscription_id FROM organizations WHERE id = {org}").scalar::<Option<String>>().await
    };
    assert_eq!(
        subscription().await?.flatten().as_deref(),
        Some("sub_1"),
        "kept, so paying its invoice brings Team back"
    );
    post(&app, event(400, "active")).await.assert_ok();
    assert_eq!(plan().await?.as_deref(), Some("team"));
    for (created, status) in [(500, "canceled"), (600, "incomplete_expired")] {
        post(&app, event(created - 50, "active")).await.assert_ok();
        assert_eq!(plan().await?.as_deref(), Some("team"));
        post(&app, event(created, status)).await.assert_ok();
        assert_eq!(plan().await?.as_deref(), Some("free"), "{status}");
        assert_eq!(subscription().await?.flatten(), None, "{status}: a new Checkout can start Team");
    }
    Ok(())
}
