//! Each subscription's own allowance period (sc-9388, Nathan, 4 Dec 2026): Team's monthly credits renew on the
//! subscription's billing day, Free's on the 1st of the month (UTC). Moving from Free to Team mid-month starts Team's
//! period then, with Team's allowance and nothing left over from Free; moving back to Free counts the calendar month's
//! credits, whatever plan they were used on, so no month gets a second allowance.

use app::domain::credits;
use app::models::Organization;
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::Sha256;

const SECRET: &str = "whsec_test";

fn stripe() -> Application {
    app::testing::configure().with_env("VISUALCI_STRIPE_WEBHOOK_SECRET", SECRET).create()
}

fn at(time: &str) -> laravel::time::Timestamp {
    time.parse().unwrap()
}

async fn post(app: &Application, event: serde_json::Value) -> TestResponse {
    let body = event.to_string();
    let now = laravel::now().timestamp().as_second();
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(format!("{now}.{body}").as_bytes());
    let signature = format!("t={now},v1={}", hex::encode(mac.finalize().into_bytes()));
    app.post("/webhooks/stripe")
        .header("stripe-signature", signature)
        .header("content-type", "application/json")
        .body(body)
        .await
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

/// Credits a build used at the clock's time.
async fn used(org: i64, credits: i64) -> laravel::Result<()> {
    let (amount, when) = (-credits, laravel::now().timestamp());
    db::query!(
        "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, created_at) \
         VALUES ({org}, {amount}, 0, 'build', {when})"
    )
    .insert()
    .await?;
    Ok(())
}

async fn usage(org: i64) -> laravel::Result<serde_json::Value> {
    credits::usage(&Organization::find_or_fail(org).await?).await
}

async fn subscribe(app: &Application, org: i64) {
    let now = laravel::now().timestamp().as_second();
    post(
        app,
        json!({ "type": "checkout.session.completed", "created": now, "data": { "object": {
            "mode": "subscription", "payment_status": "paid", "subscription": "sub_1", "customer": "cus_1",
            "metadata": { "organization_id": org.to_string() } } } }),
    )
    .await
    .assert_ok();
}

#[laravel::test(app = stripe)]
async fn moving_to_team_mid_month_starts_teams_period_then_with_teams_allowance(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(at("2027-03-05T09:00:00Z"));
    let org = org().await?;
    used(org, 20_000).await?;

    app.travel_to(at("2027-03-10T12:00:00Z"));
    subscribe(&app, org).await;
    let now = usage(org).await?;
    assert_eq!(now["plan"]["id"], "team");
    assert_eq!(now["credits_this_month"], 0, "Free's credits aren't Team's: {now}");
    assert_eq!(now["renews_at"], "2027-04-10T00:00:00Z", "a month after the subscription started");
    let org_row = Organization::find_or_fail(org).await?;
    assert_eq!(credits::credits_left(&org_row).await?, 1_000_000, "Team's allowance, and nothing left over from Free");

    // Stripe's own anchor, when an event carries it, is the one kept.
    app.travel_to(at("2027-03-10T12:01:00Z"));
    let anchor = at("2027-03-10T12:00:07Z").as_second();
    let now_s = laravel::now().timestamp().as_second();
    post(
        &app,
        json!({ "type": "customer.subscription.updated", "created": now_s, "data": { "object": {
            "id": "sub_1", "customer": "cus_1", "status": "active", "billing_cycle_anchor": anchor,
            "metadata": { "organization_id": org.to_string() } } } }),
    )
    .await
    .assert_ok();
    assert_eq!(usage(org).await?["renews_at"], "2027-04-10T00:00:00Z");

    // Used in March's period, then a new period on 10 April.
    app.travel_to(at("2027-04-01T00:00:00Z"));
    used(org, 300_000).await?;
    assert_eq!(usage(org).await?["credits_this_month"], 300_000, "the 1st isn't Team's renewal");
    app.travel_to(at("2027-04-11T00:00:00Z"));
    let april = usage(org).await?;
    assert_eq!(april["credits_this_month"], 0, "{april}");
    assert_eq!(april["renews_at"], "2027-05-10T00:00:00Z");
    Ok(())
}

#[laravel::test(app = stripe)]
async fn moving_back_to_free_counts_the_calendar_month_whatever_plan_it_was_used_on(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(at("2027-03-10T12:00:00Z"));
    let org = org().await?;
    subscribe(&app, org).await;
    app.travel_to(at("2027-04-05T00:00:00Z"));
    used(org, 10_000).await?;
    app.travel_to(at("2027-04-15T00:00:00Z"));
    used(org, 30_000).await?;
    assert_eq!(usage(org).await?["credits_this_month"], 30_000, "Team's period began on 10 April");

    app.travel_to(at("2027-04-20T00:00:00Z"));
    let now_s = laravel::now().timestamp().as_second();
    post(
        &app,
        json!({ "type": "customer.subscription.deleted", "created": now_s, "data": { "object": {
            "id": "sub_1", "customer": "cus_1", "metadata": { "organization_id": org.to_string() } } } }),
    )
    .await
    .assert_ok();
    let free = usage(org).await?;
    assert_eq!(free["plan"]["id"], "free");
    assert_eq!(free["credits_this_month"], 40_000, "all of April's credits count against Free's: {free}");
    assert_eq!(free["out_of_credits"], true, "no second allowance this month");
    assert_eq!(free["renews_at"], "2027-05-01T00:00:00Z");
    Ok(())
}

#[test]
fn teams_period_rolls_on_its_billing_day_and_a_31st_ends_months_early() {
    let anchor = Some(at("2027-01-31T08:00:00Z"));
    let period = |now: &str| {
        let p = credits::period_at("team", anchor, at(now));
        (p.start.to_string(), p.end.to_string())
    };
    assert_eq!(period("2027-02-10T00:00:00Z"), ("2027-01-31T00:00:00Z".into(), "2027-02-28T00:00:00Z".into()));
    assert_eq!(period("2027-03-01T00:00:00Z"), ("2027-02-28T00:00:00Z".into(), "2027-03-31T00:00:00Z".into()));
    assert_eq!(period("2027-03-31T08:00:00Z"), ("2027-03-31T00:00:00Z".into(), "2027-04-30T00:00:00Z".into()));
    // Free, and Team without a subscription (staff set it by hand), keep calendar months.
    for (plan, anchor) in [("free", anchor), ("team", None)] {
        let p = credits::period_at(plan, anchor, at("2027-02-10T00:00:00Z"));
        assert_eq!(
            (p.start.to_string(), p.end.to_string()),
            ("2027-02-01T00:00:00Z".into(), "2027-03-01T00:00:00Z".into())
        );
    }
}

async fn subscription(app: &Application, org: i64, created: &str, status: &str, anchor: Option<&str>) {
    let mut object = json!({ "id": "sub_1", "customer": "cus_1", "status": status,
        "metadata": { "organization_id": org.to_string() } });
    if let Some(anchor) = anchor {
        object["billing_cycle_anchor"] = json!(at(anchor).as_second());
    }
    post(
        app,
        json!({ "type": "customer.subscription.updated", "created": at(created).as_second(), "data": { "object": object } }),
    )
    .await
    .assert_ok();
}

#[laravel::test(app = stripe)]
async fn an_unpaid_subscription_paid_again_comes_back_to_its_own_period(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2027-03-10T12:00:00Z"));
    let org = org().await?;
    subscribe(&app, org).await;
    app.travel_to(at("2027-03-20T00:00:00Z"));
    used(org, 100_000).await?;

    // The card's retries are over: Free, on the calendar month, and the 100,000 Team used count against it.
    app.travel_to(at("2027-03-25T00:00:00Z"));
    subscription(&app, org, "2027-03-25T00:00:00Z", "unpaid", None).await;
    let unpaid = usage(org).await?;
    assert_eq!(
        (unpaid["plan"]["id"].as_str(), unpaid["out_of_credits"].as_bool()),
        (Some("free"), Some(true)),
        "{unpaid}"
    );

    // Paid: Team again, on the subscription's own billing day, with what it used this period.
    subscription(&app, org, "2027-03-25T00:00:01Z", "active", Some("2027-03-10T12:00:00Z")).await;
    let paid = usage(org).await?;
    assert_eq!(paid["credits_this_month"], 100_000, "{paid}");
    assert_eq!(paid["renews_at"], "2027-04-10T00:00:00Z");

    // A late, older event changes nothing.
    subscription(&app, org, "2027-03-24T00:00:00Z", "canceled", None).await;
    let still = usage(org).await?;
    assert_eq!(
        (still["plan"]["id"].as_str(), still["renews_at"].as_str()),
        (Some("team"), Some("2027-04-10T00:00:00Z"))
    );
    Ok(())
}

#[laravel::test(app = stripe)]
async fn a_build_after_upgrading_draws_on_teams_period_not_the_calendar_month(app: Application) -> laravel::Result<()> {
    app.travel_to(at("2027-03-05T09:00:00Z"));
    let org = org().await?;
    used(org, 20_000).await?;
    app.travel_to(at("2027-03-10T12:00:00Z"));
    subscribe(&app, org).await;
    // All of Team's allowance: nothing comes from pack credits, which Free's 20,000 would have taken on calendar months.
    credits::spend(org, 1_000_000, "build", None, None, None).await?;
    assert_eq!(Organization::find_or_fail(org).await?.credits_balance, 0, "drawn from Team's 1,000,000");
    let u = usage(org).await?;
    assert_eq!(u["out_of_credits"], true, "and that's all of it: {u}");
    Ok(())
}

#[laravel::test(app = stripe)]
async fn a_gallerys_charges_on_the_billing_day_all_count_in_the_new_period(app: Application) -> laravel::Result<()> {
    // A gallery is charged in one row per project and UTC day: Team's period starts at midnight on its billing day, not
    // at the time of day it subscribed, or that day's row would be dated before the period and never counted.
    app.travel_to(at("2027-03-10T12:00:00Z"));
    let org = org().await?;
    subscribe(&app, org).await;
    let organization = Organization::find_or_fail(org).await?;
    let project = app::testing::fixtures::project(&organization, "site").await?;
    app.travel_to(at("2027-04-10T09:00:00Z"));
    assert!(credits::spend_gallery(&project, 20, 1_000).await?);
    app.travel_to(at("2027-04-10T15:00:00Z"));
    assert!(credits::spend_gallery(&project, 20, 1_000).await?);
    let april = usage(org).await?;
    assert_eq!(
        (april["credits_this_month"].as_i64(), april["renews_at"].as_str()),
        (Some(40), Some("2027-05-10T00:00:00Z"))
    );
    Ok(())
}

/// The open source pool is a calendar month's on every plan ("1,000,000 credits a month … on any plan"): moving to
/// Team mid-month doesn't start a second pool, as Team's own allowance starts again (sc-9146).
#[laravel::test(app = stripe)]
async fn the_open_source_pool_counts_the_calendar_month_across_a_move_to_team(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    app.travel_to(at("2027-03-05T09:00:00Z"));
    let when = laravel::now().timestamp();
    db::query!(
        "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, open_source_credits, created_at) \
         VALUES ({org}, -400000, 0, 'build', 400000, {when})"
    )
    .insert()
    .await?;
    app.travel_to(at("2027-03-10T12:00:00Z"));
    subscribe(&app, org).await;
    assert_eq!(credits::pool_used_this_month(org).await?, 400_000, "the pool used on Free still counts");
    app.travel_to(at("2027-04-01T00:00:00Z"));
    assert_eq!(credits::pool_used_this_month(org).await?, 0, "a new pool on the 1st, mid-period for Team");
    Ok(())
}

/// A subscription set to cancel at the end of its period gets no new period on its last day: Team periods start at
/// 00:00 UTC on the billing day, but Stripe ends the subscription at the anchor's time of day, so the paid period runs
/// on to then. Undoing the cancellation brings the next period back (sc-9146).
#[laravel::test(app = stripe)]
async fn a_cancelling_subscription_gets_no_new_period_on_its_last_day(app: Application) -> laravel::Result<()> {
    let org = org().await?;
    let anchor = at("2027-03-10T18:00:00Z").as_second();
    let ends = at("2027-04-10T18:00:00Z").as_second();
    let updated = |cancel: bool| {
        let now = laravel::now().timestamp().as_second();
        json!({ "type": "customer.subscription.updated", "created": now, "data": { "object": {
            "id": "sub_1", "customer": "cus_1", "status": "active", "billing_cycle_anchor": anchor,
            "cancel_at_period_end": cancel, "current_period_end": ends,
            "metadata": { "organization_id": org.to_string() } } } })
    };
    app.travel_to(at("2027-03-20T12:00:00Z"));
    post(&app, updated(true)).await.assert_ok();
    app.travel_to(at("2027-04-10T09:00:00Z"));
    let p = credits::period(org).await?;
    assert_eq!((p.start, p.end), (at("2027-03-10T00:00:00Z"), at("2027-04-10T18:00:00Z")), "the paid period runs on");
    post(&app, updated(false)).await.assert_ok();
    let p = credits::period(org).await?;
    assert_eq!(p.start, at("2027-04-10T00:00:00Z"), "a cancellation undone starts the next period as usual");
    // Cancelling again, and Stripe's deletion never arriving: once the end has passed, periods carry on as usual
    // instead of staying stuck in the old one.
    post(&app, updated(true)).await.assert_ok();
    app.travel_to(at("2027-05-15T12:00:00Z"));
    let p = credits::period(org).await?;
    assert_eq!(p.start, at("2027-05-10T00:00:00Z"), "an end already past changes nothing");
    Ok(())
}
