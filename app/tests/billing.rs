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
        "mode": "subscription", "payment_status": "paid", "subscription": "sub_1", "customer": "cus_1", "metadata": meta } } }),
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
    assert!(app::billing::check(&stripe("sk_test_x"), true, false).is_err());
    assert!(app::billing::check(&stripe("rk_test_x"), true, false).is_err());
    assert!(app::billing::check(&stripe("rk_live_x"), true, false).is_ok());
    assert!(app::billing::check(&stripe("sk_test_x"), false, false).is_ok());
    // A self-hosted server takes no payments, so a test key left in its settings is no harm
    assert!(app::billing::check(&stripe("sk_test_x"), true, true).is_ok());
    // Unset, production doesn't start at all (tests/hosts.rs): there's no key to check
    let unset = app::config::Stripe { secret_key: None, webhook_secret: None };
    assert!(app::billing::check(&unset, false, false).is_ok());
}

#[test]
fn visualci_coms_own_deployment_is_never_self_hosted() {
    use app::billing::check_self_hosted;
    for url in ["https://app.visualci.com", "https://visualci.com/", "https://API.visualci.com:443", "mcp.visualci.com"]
    {
        assert!(check_self_hosted(true, &[url]).is_err(), "{url}");
        assert!(check_self_hosted(false, &[url]).is_ok(), "{url}: not self-hosted, nothing to refuse");
    }
    for url in ["https://visualci.example.com", "https://notvisualci.com", "https://visualci.com.example.org"] {
        assert!(check_self_hosted(true, &[url]).is_ok(), "{url}");
    }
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
    let failed = format!("Payment for INV-1 failed. {}", app::billing::webhook::INVOICE_FAILED_ADVICE);
    db::query!("UPDATE organizations SET billing_problem = {failed} WHERE id = {org}").update().await?;
    let mut paid = paid;
    paid["data"]["object"]["number"] = json!("INV-1");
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

async fn problem(org: i64) -> laravel::Result<Option<String>> {
    Ok(db::query!("SELECT billing_problem FROM organizations WHERE id = {org}")
        .scalar::<Option<String>>()
        .await?
        .flatten())
}

/// A pack paid by a method that settles later (a bank debit) completes Checkout unpaid and is credited when
/// `async_payment_succeeded` comes, once however often Stripe sends it (sc-9146).
#[laravel::test(app = stripe)]
async fn a_pack_paid_later_is_credited_when_the_payment_succeeds(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let session = |kind: &str, status: &str| {
        json!({ "type": kind, "created": 100, "data": { "object": {
            "id": "cs_2", "mode": "payment", "payment_status": status,
            "metadata": { "organization_id": org.to_string(), "kind": "credit_pack", "packs": "1" } } } })
    };
    post(&app, session("checkout.session.completed", "unpaid"))
        .await
        .assert_ok()
        .assert_json_path("ignored", "not paid");
    let balance =
        || async { db::query!("SELECT credits_balance FROM organizations WHERE id = {org}").scalar::<i64>().await };
    assert_eq!(balance().await?, Some(0));
    for _ in 0..2 {
        post(&app, session("checkout.session.async_payment_succeeded", "paid")).await.assert_ok();
    }
    assert_eq!(balance().await?, Some(app::billing::CREDIT_PACK.credits));
    Ok(())
}

/// A paid invoice settles the problem it caused and no other: an automatic pack's invoice leaves the subscription's
/// failed renewal, the subscription's invoice clears it, and a project that left the open source pool stays (sc-9146).
#[laravel::test(app = stripe)]
async fn a_paid_invoice_settles_only_its_own_problem(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let renewal_failed = "The Team subscription's last payment failed. Update the card in Manage billing.";
    db::query!("UPDATE organizations SET billing_problem = {renewal_failed} WHERE id = {org}").update().await?;
    let invoice = |object: serde_json::Value| {
        let mut object = object;
        object["metadata"]["organization_id"] = json!(org.to_string());
        json!({ "type": "invoice.paid", "created": 1_800_000_000, "data": { "object": object } })
    };
    post(&app, invoice(json!({ "id": "in_pack", "number": "INV-7", "metadata": { "kind": "auto_reload" } })))
        .await
        .assert_ok();
    assert_eq!(problem(org).await?.as_deref(), Some(renewal_failed), "a pack's invoice isn't the renewal");
    post(&app, invoice(json!({ "id": "in_sub", "number": "INV-8", "subscription": "sub_1", "metadata": {} })))
        .await
        .assert_ok();
    assert_eq!(problem(org).await?, None, "the subscription's invoice settles its renewal");
    let left_pool = "acme/web is no longer an open source project: its repository is private.";
    db::query!("UPDATE organizations SET billing_problem = {left_pool} WHERE id = {org}").update().await?;
    post(&app, invoice(json!({ "id": "in_sub2", "number": "INV-9", "subscription": "sub_1", "metadata": {} })))
        .await
        .assert_ok();
    assert_eq!(problem(org).await?.as_deref(), Some(left_pool));
    Ok(())
}

/// Turning automatic packs back on clears the declined pack it was asked for, and leaves any other problem (sc-9146).
#[laravel::test(app = with_stripe_key)]
async fn turning_automatic_packs_on_clears_only_their_own_problem(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    db::query!("UPDATE organizations SET plan = 'team' WHERE id = {org}").update().await?;
    let admin = member(org, "admin@example.com", "admin").await?;
    let turn_on = || {
        app.put("/api/ui/orgs/acme/billing/auto-reload")
            .acting_as(&admin)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "packs": 2 }))
    };
    let declined = app::billing::webhook::AUTO_PACK_DECLINED;
    db::query!("UPDATE organizations SET billing_problem = {declined} WHERE id = {org}").update().await?;
    turn_on().await.assert_ok();
    assert_eq!(problem(org).await?, None);
    let two = "This organization has two Team subscriptions. Cancel one in Manage billing.";
    db::query!("UPDATE organizations SET billing_problem = {two} WHERE id = {org}").update().await?;
    turn_on().await.assert_ok();
    assert_eq!(problem(org).await?.as_deref(), Some(two));
    Ok(())
}

/// The plan change email is recorded in the same transaction as the plan, so a plan that changed always has its
/// email, and Stripe's retry of the event records no second one (sc-9146).
#[laravel::test(app = stripe)]
async fn a_plan_change_records_its_email_with_the_change(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    db::query!("UPDATE organizations SET billing_email = 'billing@example.com' WHERE id = {org}").update().await?;
    let event = json!({ "type": "checkout.session.completed", "created": 100, "data": { "object": {
        "mode": "subscription", "payment_status": "paid", "subscription": "sub_1", "customer": "cus_1",
        "metadata": { "organization_id": org.to_string() } } } });
    post(&app, event.clone()).await.assert_ok();
    post(&app, event).await.assert_ok();
    let emails: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM emails WHERE organization_id = {org} AND kind = 'plan_changed' \
           AND recipient = 'billing@example.com'"
    )
    .scalar()
    .await?;
    assert_eq!(emails, Some(1));
    Ok(())
}

/// Two Team checkouts in the same half hour (two tabs, a double click) send Stripe the same idempotency key and the
/// same session expiry, so Stripe returns one session and they can't start two subscriptions (sc-9146).
#[laravel::test(app = with_stripe_key)]
async fn checkouts_in_the_same_half_hour_share_one_stripe_session(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let admin = member(org, "admin@example.com", "admin").await?;
    let stripe = client::fake()
        .with("api.stripe.com/*", json!({ "id": "cs_1", "url": "https://checkout.stripe.test/cs_1", "data": [] }));
    for _ in 0..2 {
        app.post("/api/ui/orgs/acme/billing/checkout")
            .acting_as(&admin)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "plan": "team" }))
            .await
            .assert_ok();
    }
    let sessions: Vec<_> = stripe.sent().into_iter().filter(|r| r.url().ends_with("/v1/checkout/sessions")).collect();
    assert_eq!(sessions.len(), 2);
    let key = |i: usize| sessions[i].header("idempotency-key").map(str::to_string);
    assert!(key(0).is_some_and(|k| k.starts_with(&format!("visualci-team-checkout-{org}-"))), "{:?}", key(0));
    assert_eq!(key(0), key(1));
    assert_eq!(sessions[0].body(), sessions[1].body(), "Stripe refuses a reused key with other parameters");
    Ok(())
}

#[test]
fn a_checkout_window_is_half_an_hour_and_its_session_outlives_it() {
    use app::billing::routes::checkout_window;
    let (key, expires) = checkout_window(7, 1_800_000_000);
    assert_eq!(key, "visualci-team-checkout-7-1000000");
    assert_eq!(expires - 1_800_000_000, 3600, "the start of a window: an hour");
    assert_eq!(checkout_window(7, 1_800_001_799).0, key, "the same window");
    assert_eq!(expires - 1_800_001_799, 1801, "its end: just over 30 minutes, Stripe's minimum");
    assert_ne!(checkout_window(7, 1_800_001_800).0, key);
    assert_ne!(checkout_window(8, 1_800_000_000).0, key);
}

fn stripe_with_key() -> Application {
    app::testing::configure()
        .with_envs([("VISUALCI_STRIPE_WEBHOOK_SECRET", SECRET), ("VISUALCI_STRIPE_SECRET_KEY", "sk_test_x")])
        .create()
}

/// Stripe as the refunds see it: payment intent `pi_pack` paid Checkout session `cs_9`, `pi_reload` paid automatic
/// pack invoice `in_9`, and charge `ch_1` (customer `cus_1`) is the one disputed.
fn stripe_charges() -> client::HttpFake {
    client::fake().with("api.stripe.com/*", |r: &client::Request| -> client::FakeResponse {
        let url = r.url().to_string();
        let path = url.split_once("/v1/").map_or("", |(_, p)| p).split('?').next().unwrap_or("").to_string();
        let empty = client::response().json(json!({ "data": [] }));
        match path.as_str() {
            "checkout/sessions" if url.contains("pi_pack") => {
                client::response().json(json!({ "data": [{ "id": "cs_9" }] }))
            }
            "invoice_payments" if url.contains("pi_reload") => {
                client::response().json(json!({ "data": [{ "invoice": "in_9" }] }))
            }
            "charges/ch_1" => {
                client::response().json(json!({
                "id": "ch_1", "customer": "cus_1", "payment_intent": "pi_pack", "amount": 2000, "amount_refunded": 0 }))
            }
            _ => empty,
        }
    })
}

/// An organization with Stripe customer `cus_1` that bought 2 packs through Checkout `cs_9`.
async fn org_with_packs() -> laravel::Result<i64> {
    let org = org().await?;
    db::query!("UPDATE organizations SET stripe_customer_id = 'cus_1' WHERE id = {org}").update().await?;
    app::domain::credits::add_purchased_credits(org, 2 * app::billing::CREDIT_PACK.credits, "packs: cs_9").await?;
    Ok(org)
}

async fn balance(org: i64) -> laravel::Result<i64> {
    Ok(db::query!("SELECT credits_balance FROM organizations WHERE id = {org}").scalar::<i64>().await?.unwrap_or(-1))
}

fn refunded(charge: &str, intent: &str, refunded: i64) -> serde_json::Value {
    json!({ "type": "charge.refunded", "created": 100, "livemode": false, "data": { "object": {
        "id": charge, "customer": "cus_1", "payment_intent": intent, "amount": 2000, "amount_refunded": refunded } } })
}

/// A refund takes back its share of the pack's credits, once however often Stripe sends it, and a second refund the
/// rest (terms.md: "If a payment is refunded or disputed, the credits it bought are removed"; sc-9146).
#[laravel::test(app = stripe_with_key)]
async fn a_refund_takes_back_its_share_of_the_credits_once(app: Application) -> laravel::Result<()> {
    let _stripe = stripe_charges();
    let org = org_with_packs().await?;
    let pack = app::billing::CREDIT_PACK.credits;
    for _ in 0..2 {
        post(&app, refunded("ch_2", "pi_pack", 1000)).await.assert_ok();
        assert_eq!(balance(org).await?, pack, "half refunded: one pack's credits back, once");
    }
    post(&app, refunded("ch_2", "pi_pack", 2000)).await.assert_ok();
    assert_eq!(balance(org).await?, 0);
    Ok(())
}

/// Credits already spent can't be taken back: the balance stops at zero, and a pack bought afterwards keeps its credits.
#[laravel::test(app = stripe_with_key)]
async fn a_refund_never_takes_more_than_is_left(app: Application) -> laravel::Result<()> {
    let _stripe = stripe_charges();
    let org = org_with_packs().await?;
    let pack = app::billing::CREDIT_PACK.credits;
    app::domain::credits::add_credits(org, -(2 * pack - 10), "build", None).await?;
    post(&app, refunded("ch_2", "pi_pack", 2000)).await.assert_ok();
    assert_eq!(balance(org).await?, 0);
    app::domain::credits::add_purchased_credits(org, pack, "packs: cs_10").await?;
    post(&app, refunded("ch_2", "pi_pack", 2000)).await.assert_ok();
    assert_eq!(balance(org).await?, pack, "the new pack isn't charged for the old refund");
    Ok(())
}

/// An automatic pack's charge is traced through its invoice; a subscription's charge bought no credits.
#[laravel::test(app = stripe_with_key)]
async fn refunds_are_traced_to_automatic_packs_and_skip_subscriptions(app: Application) -> laravel::Result<()> {
    let _stripe = stripe_charges();
    let org = org_with_packs().await?;
    let pack = app::billing::CREDIT_PACK.credits;
    app::domain::credits::add_purchased_credits(org, pack, "auto-reload: in_9").await?;
    post(&app, refunded("ch_3", "pi_subscription", 2000))
        .await
        .assert_ok()
        .assert_json_path("ignored", "the charge bought no credits");
    assert_eq!(balance(org).await?, 3 * pack);
    post(&app, refunded("ch_4", "pi_reload", 2000)).await.assert_ok();
    assert_eq!(balance(org).await?, 2 * pack);
    Ok(())
}

/// A dispute takes back all the pack's credits; won, it gives them back once; lost, they stay removed.
#[laravel::test(app = stripe_with_key)]
async fn a_dispute_takes_the_credits_and_a_won_one_gives_them_back(app: Application) -> laravel::Result<()> {
    let _stripe = stripe_charges();
    let org = org_with_packs().await?;
    let pack = app::billing::CREDIT_PACK.credits;
    let dispute = |kind: &str, status: &str| {
        json!({ "type": kind, "created": 100, "livemode": false, "data": { "object": {
            "id": "dp_1", "charge": "ch_1", "payment_intent": "pi_pack", "status": status } } })
    };
    post(&app, dispute("charge.dispute.created", "needs_response")).await.assert_ok();
    assert_eq!(balance(org).await?, 0);
    for _ in 0..2 {
        post(&app, dispute("charge.dispute.closed", "won")).await.assert_ok();
        assert_eq!(balance(org).await?, 2 * pack, "given back once");
    }
    post(&app, dispute("charge.dispute.closed", "lost")).await.assert_ok();
    assert_eq!(balance(org).await?, 2 * pack, "a late 'lost' after 'won' changes nothing");
    Ok(())
}

#[test]
fn a_refunded_share_rounds_down() {
    use app::billing::reversals::refunded_share;
    assert_eq!(refunded_share(500_000, 2000, 1000), 250_000);
    assert_eq!(refunded_share(500_000, 3000, 1000), 166_666);
    assert_eq!(refunded_share(500_000, 2000, 5000), 500_000, "never more than the purchase");
    assert_eq!(refunded_share(500_000, 0, 0), 0);
}

/// A refund while a dispute is open takes nothing more (the dispute took it all); won, the dispute gives back only
/// what the refund doesn't keep.
#[laravel::test(app = stripe_with_key)]
async fn a_won_dispute_keeps_a_refunds_share(app: Application) -> laravel::Result<()> {
    let _stripe = stripe_charges();
    let org = org_with_packs().await?;
    let pack = app::billing::CREDIT_PACK.credits;
    let dispute = |kind: &str, status: &str| {
        json!({ "type": kind, "created": 100, "livemode": false, "data": { "object": {
            "id": "dp_1", "charge": "ch_1", "payment_intent": "pi_pack", "status": status } } })
    };
    post(&app, dispute("charge.dispute.created", "needs_response")).await.assert_ok();
    assert_eq!(balance(org).await?, 0);
    post(&app, refunded("ch_1", "pi_pack", 1000)).await.assert_ok();
    assert_eq!(balance(org).await?, 0);
    post(&app, dispute("charge.dispute.closed", "won")).await.assert_ok();
    assert_eq!(balance(org).await?, pack, "half was refunded: that half stays taken");
    Ok(())
}

/// Stripe as a late `invoice.payment_failed` finds it: `in_late` was paid since (the card was updated), `in_void` is a
/// declined automatic pack the reload voided, and `in_open` is still failing.
fn stripe_invoices() -> client::HttpFake {
    client::fake().with("api.stripe.com/*", |r: &client::Request| -> client::FakeResponse {
        let url = r.url().to_string();
        let status = ["in_late:paid", "in_void:void", "in_open:open"]
            .iter()
            .find_map(|s| s.split_once(':').filter(|(id, _)| url.contains(&format!("invoices/{id}"))))
            .map_or("open", |(_, st)| st);
        client::response().json(json!({ "status": status }))
    })
}

/// A failed payment's event that arrives after its invoice was paid (Stripe retries deliveries for days, in any order)
/// shows no problem and leaves automatic packs on; one for a voided automatic pack leaves the reload's own message; one
/// whose invoice is still open shows the problem (sc-9146).
#[laravel::test(app = stripe_with_key)]
async fn a_late_failed_payment_event_for_a_settled_invoice_changes_nothing(app: Application) -> laravel::Result<()> {
    let _stripe = stripe_invoices();
    let org = org().await?;
    let failed = |id: &str, number: &str| {
        json!({ "type": "invoice.payment_failed", "created": 100, "livemode": false, "data": { "object": {
            "id": id, "number": number, "metadata": { "organization_id": org.to_string() } } } })
    };
    post(&app, failed("in_late", "INV-1")).await.assert_ok();
    let paused = || async {
        db::query!("SELECT reloads_paused_at IS NOT NULL FROM organizations WHERE id = {org}").scalar::<bool>().await
    };
    assert_eq!(problem(org).await?, None, "the invoice was paid since");
    assert_eq!(paused().await?, Some(false), "automatic packs stay on");
    let declined = app::billing::webhook::AUTO_PACK_DECLINED;
    db::query!("UPDATE organizations SET billing_problem = {declined}, reloads_paused_at = now() WHERE id = {org}")
        .update()
        .await?;
    post(&app, failed("in_void", "INV-2")).await.assert_ok();
    assert_eq!(problem(org).await?.as_deref(), Some(declined), "the reload's own message stays");
    db::query!("UPDATE organizations SET billing_problem = NULL, reloads_paused_at = NULL WHERE id = {org}")
        .update()
        .await?;
    post(&app, failed("in_open", "INV-3")).await.assert_ok();
    assert!(problem(org).await?.unwrap_or_default().contains("INV-3"));
    assert_eq!(paused().await?, Some(true));
    Ok(())
}

/// A subscription's Checkout that hasn't been paid yet (a bank debit that settles later) doesn't move the organization to
/// Team: its payment succeeding does. An unpaid one that fails would otherwise give a month's allowance for nothing, again
/// with each new Checkout (sc-9146).
#[laravel::test(app = stripe)]
async fn team_starts_when_the_first_payment_succeeds_not_when_checkout_ends(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let session = |kind: &str, status: &str, created: i64| {
        json!({ "type": kind, "created": created, "data": { "object": {
            "id": "cs_sub", "mode": "subscription", "payment_status": status, "subscription": "sub_1", "customer": "cus_1",
            "metadata": { "organization_id": org.to_string() } } } })
    };
    let plan = || async { db::query!("SELECT plan FROM organizations WHERE id = {org}").scalar::<String>().await };
    post(&app, session("checkout.session.completed", "unpaid", 100))
        .await
        .assert_ok()
        .assert_json_path("ignored", "not paid");
    assert_eq!(plan().await?.as_deref(), Some("free"));
    post(&app, session("checkout.session.async_payment_succeeded", "paid", 200)).await.assert_ok();
    assert_eq!(plan().await?.as_deref(), Some("team"));
    Ok(())
}

/// Staff organizations aren't billed: a subscription event for their customer leaves the plan as it is (sc-9146).
#[laravel::test(app = stripe)]
async fn subscription_events_leave_a_staff_organization_staff(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    db::query!("UPDATE organizations SET plan = 'staff', stripe_customer_id = 'cus_1' WHERE id = {org}")
        .update()
        .await?;
    post(
        &app,
        json!({ "type": "customer.subscription.deleted", "created": 100, "data": { "object": {
            "id": "sub_1", "customer": "cus_1", "status": "canceled" } } }),
    )
    .await
    .assert_ok();
    let plan = db::query!("SELECT plan FROM organizations WHERE id = {org}").scalar::<String>().await?;
    assert_eq!(plan.as_deref(), Some("staff"));
    Ok(())
}

/// Team's first period starts on the day Stripe bills from (the subscription's `billing_cycle_anchor`), not when the
/// Checkout event was stamped, which can fall on the next day (sc-9146).
#[laravel::test(app = stripe_with_key)]
async fn checkout_takes_teams_anchor_from_the_subscription(app: Application) -> laravel::Result<()> {
    let _stripe = client::fake().with("api.stripe.com/*", |_r: &client::Request| -> client::FakeResponse {
        client::response().json(json!({ "id": "sub_1", "billing_cycle_anchor": 1_796_169_598 }))
    });
    let org = org().await?;
    post(
        &app,
        json!({ "type": "checkout.session.completed", "created": 1_796_169_605, "livemode": false, "data": { "object": {
            "mode": "subscription", "payment_status": "paid", "subscription": "sub_1", "customer": "cus_1",
            "metadata": { "organization_id": org.to_string() } } } }),
    )
    .await
    .assert_ok();
    let anchor: Option<i64> =
        db::query!("SELECT extract(epoch FROM allowance_anchor)::BIGINT FROM organizations WHERE id = {org}")
            .scalar()
            .await?;
    assert_eq!(anchor, Some(1_796_169_598), "23:59:58 the day before, not the event's 00:00:05");
    Ok(())
}

/// A subscription that turns active while its first invoice is unpaid (a bank debit still processing) doesn't move the
/// organization to Team either; one whose first invoice is paid does (sc-9146).
#[laravel::test(app = stripe_with_key)]
async fn an_active_subscription_waits_for_its_first_invoice_to_be_paid(app: Application) -> laravel::Result<()> {
    let _stripe = client::fake().with("api.stripe.com/*", |r: &client::Request| -> client::FakeResponse {
        let paid = r.url().to_string().contains("invoices/in_paid");
        client::response().json(json!({ "status": if paid { "paid" } else { "open" } }))
    });
    let org = org().await?;
    let active = |invoice: &str, created: i64| {
        json!({ "type": "customer.subscription.updated", "created": created, "livemode": false, "data": { "object": {
            "id": "sub_1", "customer": "cus_1", "status": "active", "latest_invoice": invoice,
            "metadata": { "organization_id": org.to_string() } } } })
    };
    let plan = || async { db::query!("SELECT plan FROM organizations WHERE id = {org}").scalar::<String>().await };
    post(&app, active("in_open", 100)).await.assert_ok().assert_json_path("ignored", "its first payment isn't in yet");
    assert_eq!(plan().await?.as_deref(), Some("free"));
    post(&app, active("in_paid", 200)).await.assert_ok();
    assert_eq!(plan().await?.as_deref(), Some("team"));
    Ok(())
}

/// No subscription event shows a Staff organization a billing problem (sc-9146).
#[laravel::test(app = stripe)]
async fn an_unpaid_subscription_shows_a_staff_organization_nothing(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    db::query!("UPDATE organizations SET plan = 'staff', stripe_customer_id = 'cus_1' WHERE id = {org}")
        .update()
        .await?;
    post(
        &app,
        json!({ "type": "customer.subscription.updated", "created": 100, "data": { "object": {
            "id": "sub_1", "customer": "cus_1", "status": "unpaid" } } }),
    )
    .await
    .assert_ok();
    assert_eq!(problem(org).await?, None);
    Ok(())
}

/// A subscription's first invoice paid after its subscription events were held back (a bank debit settling later, on a
/// subscription made outside Checkout) moves the organization to Team, with the subscription's anchor (sc-9146).
#[laravel::test(app = stripe_with_key)]
async fn a_paid_first_invoice_moves_the_organization_to_team(app: Application) -> laravel::Result<()> {
    let _stripe = client::fake().with("api.stripe.com/*", |_r: &client::Request| -> client::FakeResponse {
        client::response().json(
            json!({ "id": "sub_1", "customer": "cus_1", "status": "active", "billing_cycle_anchor": 1_796_169_598 }),
        )
    });
    let org = org().await?;
    post(
        &app,
        json!({ "type": "invoice.paid", "created": 1_796_400_000, "livemode": false, "data": { "object": {
            "id": "in_first", "number": "INV-1", "subscription": "sub_1", "customer": "cus_1",
            "metadata": { "organization_id": org.to_string() } } } }),
    )
    .await
    .assert_ok();
    let row = db::query!(
        "SELECT plan, stripe_subscription_id, extract(epoch FROM allowance_anchor)::BIGINT AS anchor \
         FROM organizations WHERE id = {org}"
    )
    .select_one()
    .await?
    .unwrap();
    assert_eq!(row.try_get::<String>("plan")?, "team");
    assert_eq!(row.try_get::<Option<String>>("stripe_subscription_id")?.as_deref(), Some("sub_1"));
    assert_eq!(row.try_get::<Option<i64>>("anchor")?, Some(1_796_169_598));
    Ok(())
}

/// A cancellation set before the first payment went through is kept when Checkout's payment succeeds (sc-9146).
#[laravel::test(app = stripe_with_key)]
async fn checkout_keeps_a_cancellation_set_before_the_payment_went_through(app: Application) -> laravel::Result<()> {
    let _stripe = client::fake().with("api.stripe.com/*", |_r: &client::Request| -> client::FakeResponse {
        client::response().json(json!({ "id": "sub_1", "billing_cycle_anchor": 1_796_169_598,
            "cancel_at_period_end": true, "current_period_end": 1_798_848_000 }))
    });
    let org = org().await?;
    post(
        &app,
        json!({ "type": "checkout.session.async_payment_succeeded", "created": 1_796_400_000, "livemode": false,
            "data": { "object": { "mode": "subscription", "payment_status": "paid", "subscription": "sub_1",
            "customer": "cus_1", "metadata": { "organization_id": org.to_string() } } } }),
    )
    .await
    .assert_ok();
    let ends: Option<i64> =
        db::query!("SELECT extract(epoch FROM team_ends_at)::BIGINT FROM organizations WHERE id = {org}")
            .scalar()
            .await?;
    assert_eq!(ends, Some(1_798_848_000));
    Ok(())
}
