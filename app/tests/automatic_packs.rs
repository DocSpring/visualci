//! Billing audit (sc-9146): automatic credit packs are off until an admin turns them on; when on, running low buys one
//! pack (charged once, credited once, emailed), a declined card pauses them, and the monthly limit holds. The credit
//! emails go out: 80% and 95% used, and out of credits (once a month, with a link that buys a pack). Free never owes
//! credits.

use app::events::{BuildStoppedForCredits, CreditsRanOut, CreditsSpent};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;
use serde_json::json;

fn with_stripe_key() -> Application {
    app::testing::configure()
        .with_envs([("VISUALCI_STRIPE_SECRET_KEY", "sk_test_x"), ("VISUALCI_APP_URL", "https://app.visualci.test")])
        .create()
}

/// A Team organization with a Stripe customer and subscription, a billing email, its allowance used up, no pack
/// credits, and automatic packs set to `packs` a month.
async fn team_out_of_credits(slug: &str, packs: i32) -> laravel::Result<i64> {
    let org = fixtures::organization(slug).await?;
    let id = org.id;
    db::query!(
        "UPDATE organizations SET plan = 'team', stripe_customer_id = 'cus_1', stripe_subscription_id = 'sub_1', \
           billing_email = 'billing@example.com', auto_reload_packs = {packs} WHERE id = {id}"
    )
    .update()
    .await?;
    db::query!(
        "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind) VALUES ({id}, -1000000, 0, 'build')"
    )
    .insert()
    .await?;
    Ok(id)
}

/// Stripe, as the reload sees it: the catalog, the subscription's card, and an invoice the card pays (or declines).
fn stripe(pays: bool) -> client::HttpFake {
    client::fake().with("api.stripe.com/*", move |r: &client::Request| -> client::FakeResponse {
        let path = r.url().split_once("/v1/").map_or("", |(_, p)| p).split('?').next().unwrap_or("").to_string();
        match path.as_str() {
            "prices" | "billing_portal/configurations" if r.method() == "GET" => {
                client::response().json(json!({ "data": [] }))
            }
            "subscriptions/sub_1" => {
                client::response().json(json!({ "id": "sub_1", "default_payment_method": "pm_1" }))
            }
            "invoices" => client::response().json(json!({ "id": "in_1", "status": "draft" })),
            "invoices/in_1/finalize" => client::response().json(json!({ "id": "in_1", "status": "open" })),
            "invoices/in_1/pay" if pays => client::response().json(
                json!({ "id": "in_1", "status": "paid", "hosted_invoice_url": "https://invoice.stripe.test/in_1" }),
            ),
            "invoices/in_1/pay" => {
                client::response().status(402).json(json!({ "error": { "message": "Your card was declined." } }))
            }
            _ => client::response().json(json!({ "id": format!("x_{}", path.replace('/', "_")) })),
        }
    })
}

/// A build of a new project in `org`, created over the API and moved on to processing (as finalizing does).
async fn processing_build(app: &Application, org: i64) -> laravel::Result<app::models::Build> {
    let organization = app::models::Organization::find_or_fail(org).await?;
    let project = fixtures::project(&organization, "web").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    let created = app
        .post("/api/v1/builds")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "commit": "c1", "branch": "main", "parent_commits": [] }))
        .await;
    created.assert_ok();
    db::query!("UPDATE builds SET state = 'processing' WHERE project_id = {project_id}").update().await?;
    Ok(app::models::Build::query()
        .filter(app::models::Build::project_id.eq(project_id))
        .first()
        .await?
        .expect("the build"))
}

fn posts_to(fake: &client::HttpFake, path: &str) -> usize {
    fake.sent().iter().filter(|r| r.method() == "POST" && r.url().ends_with(&format!("/v1/{path}"))).count()
}

async fn balance(org: i64) -> laravel::Result<i64> {
    Ok(db::query!("SELECT credits_balance FROM organizations WHERE id = {org}").scalar().await?.unwrap_or(0))
}

async fn emails(org: i64, kind: &str) -> laravel::Result<i64> {
    Ok(db::query!("SELECT COUNT(*) FROM emails WHERE organization_id = {org} AND kind = {kind}")
        .scalar()
        .await?
        .unwrap_or(0))
}

#[laravel::test]
async fn automatic_packs_are_off_until_an_admin_turns_them_on(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    assert_eq!(org.auto_reload_packs, 0);
    Ok(())
}

#[laravel::test(app = with_stripe_key)]
async fn running_out_buys_one_pack_charged_once_and_emailed(_app: Application) -> laravel::Result<()> {
    let org = team_out_of_credits("acme", 2).await?;
    let fake = stripe(true);
    CreditsRanOut { organization_id: org }.dispatch().await?;
    assert_eq!(balance(org).await?, 500_000, "one pack credited");
    assert_eq!(posts_to(&fake, "invoices/in_1/pay"), 1);
    assert_eq!(emails(org, "pack_bought").await?, 1);
    // Credits are no longer low: nothing more is bought, and the invoice's own webhook adds nothing.
    CreditsSpent { organization_id: org }.dispatch().await?;
    CreditsRanOut { organization_id: org }.dispatch().await?;
    assert_eq!(posts_to(&fake, "invoices/in_1/pay"), 1, "a second pack was charged");
    assert!(!app::domain::credits::add_purchased_credits(org, 500_000, "auto-reload: in_1").await?);
    assert_eq!(balance(org).await?, 500_000);
    Ok(())
}

#[laravel::test(app = with_stripe_key)]
async fn off_by_default_nothing_is_charged(_app: Application) -> laravel::Result<()> {
    let org = team_out_of_credits("acme", 0).await?;
    let fake = stripe(true);
    CreditsRanOut { organization_id: org }.dispatch().await?;
    assert_eq!(posts_to(&fake, "invoices"), 0, "an invoice was made with automatic packs off");
    assert_eq!(balance(org).await?, 0);
    Ok(())
}

#[laravel::test(app = with_stripe_key)]
async fn a_declined_card_pauses_automatic_packs_and_says_so(_app: Application) -> laravel::Result<()> {
    let org = team_out_of_credits("acme", 2).await?;
    let fake = stripe(false);
    CreditsRanOut { organization_id: org }.dispatch().await?;
    assert_eq!(balance(org).await?, 0);
    assert_eq!(posts_to(&fake, "invoices/in_1/void"), 1, "the failed invoice is voided, so Stripe doesn't retry it");
    let paused: Option<bool> =
        db::query!("SELECT reloads_paused_at IS NOT NULL FROM organizations WHERE id = {org}").scalar().await?;
    assert_eq!(paused, Some(true));
    assert_eq!(emails(org, "auto_buy_paused").await?, 1);
    // Paused: no new attempt until an admin turns them back on.
    CreditsRanOut { organization_id: org }.dispatch().await?;
    assert_eq!(posts_to(&fake, "invoices/in_1/pay"), 1);
    Ok(())
}

#[laravel::test(app = with_stripe_key)]
async fn the_monthly_limit_holds(_app: Application) -> laravel::Result<()> {
    let org = team_out_of_credits("acme", 1).await?;
    db::query!(
        "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, reference) \
         VALUES ({org}, 500000, 500000, 'purchase', 'auto-reload: in_0'), ({org}, -500000, 0, 'build', NULL)"
    )
    .insert()
    .await?;
    let fake = stripe(true);
    CreditsRanOut { organization_id: org }.dispatch().await?;
    assert_eq!(posts_to(&fake, "invoices"), 0, "a pack past the limit");
    assert_eq!(emails(org, "auto_buy_paused").await?, 1, "the limit email");
    Ok(())
}

#[laravel::test]
async fn a_stopped_build_emails_once_a_month_with_a_link_that_buys_a_pack(_app: Application) -> laravel::Result<()> {
    let org = team_out_of_credits("acme", 0).await?;
    for build_id in [1, 2] {
        BuildStoppedForCredits { build_id, organization_id: org }.dispatch().await?;
    }
    assert_eq!(emails(org, "out_of_credits").await?, 1);
    let data: serde_json::Value =
        db::query!("SELECT data FROM emails WHERE organization_id = {org} AND kind = 'out_of_credits'")
            .scalar()
            .await?
            .unwrap_or_default();
    let kind: app::notify::Kind = serde_json::from_value(data).expect("the email's kind");
    let about = app::notify::About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.test" };
    let rendered = app::notify::render(&kind, &about);
    assert!(rendered.text.contains("https://app.visualci.test/acme/billing?buy=pack"), "{}", rendered.text);
    Ok(())
}

#[laravel::test]
async fn low_credit_emails_go_out_at_80_and_95_percent_once_each(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let id = org.id;
    db::query!("UPDATE organizations SET billing_email = 'billing@example.com' WHERE id = {id}").update().await?;
    app::domain::credits::spend(id, 20_000, "build", None, None, None).await?;
    CreditsSpent { organization_id: id }.dispatch().await?;
    CreditsSpent { organization_id: id }.dispatch().await?;
    assert_eq!(emails(id, "credits_low").await?, 1, "80% of Free's 25,000");
    app::domain::credits::spend(id, 4_000, "build", None, None, None).await?;
    CreditsSpent { organization_id: id }.dispatch().await?;
    assert_eq!(emails(id, "credits_low").await?, 2, "and 95%");
    Ok(())
}

#[laravel::test]
async fn free_never_owes_credits(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let id = org.id;
    // 100 pack credits left from an earlier Team plan.
    app::domain::credits::add_credits(id, 100, "purchase", Some("packs: cs_old")).await?;
    app::domain::credits::spend(id, 30_000, "build", None, None, None).await?;
    assert_eq!(balance(id).await?, 0, "5,000 past the allowance: the 100 pack credits go, the rest is forgiven");
    // Upgrading and buying a pack gives the whole pack.
    db::query!("UPDATE organizations SET plan = 'team' WHERE id = {id}").update().await?;
    app::domain::credits::add_purchased_credits(id, 500_000, "packs: cs_new").await?;
    assert_eq!(balance(id).await?, 500_000);
    Ok(())
}

#[laravel::test(app = with_stripe_key)]
async fn an_automatic_pack_lets_a_build_that_ran_out_go_on(app: Application) -> laravel::Result<()> {
    let org = team_out_of_credits("acme", 1).await?;
    let _stripe = stripe(true);
    let build = processing_build(&app, org).await?;
    let build = app::domain::processing::stop_if_out_of_credits(build).await?;
    assert_eq!(build.state, "processing", "the pack was bought before the build was stopped");
    assert_eq!(balance(org).await?, 500_000);
    Ok(())
}

#[laravel::test(app = with_stripe_key)]
async fn stripe_failing_never_fails_more_than_the_credits_do(app: Application) -> laravel::Result<()> {
    let org = team_out_of_credits("acme", 1).await?;
    let stripe = client::fake()
        .with("api.stripe.com/*", client::response().status(500).json(json!({ "error": { "message": "down" } })));
    CreditsSpent { organization_id: org }.dispatch().await?;
    let tried = stripe.sent().len();
    assert!(tried > 0, "the reload tried Stripe");
    let build = processing_build(&app, org).await?;
    let build = app::domain::processing::stop_if_out_of_credits(build).await?;
    assert_eq!(build.state, "failed", "out of credits, as without automatic packs");
    assert_eq!(build.error_code.as_deref(), Some("out_of_credits"));
    // The claim stays until it's stale (five minutes): a charge whose outcome is unknown isn't tried again meanwhile.
    let released: Option<bool> =
        db::query!("SELECT reload_started_at IS NULL FROM organizations WHERE id = {org}").scalar().await?;
    assert_eq!(released, Some(false), "the reload's claim is kept after an error");
    assert_eq!(stripe.sent().len(), tried, "running out again doesn't call Stripe while the claim holds");
    Ok(())
}

#[laravel::test(app = with_stripe_key)]
async fn a_pay_call_cut_off_after_the_charge_credits_the_pack(_app: Application) -> laravel::Result<()> {
    let org = team_out_of_credits("acme", 1).await?;
    let fake = client::fake().with("api.stripe.com/*", move |r: &client::Request| -> client::FakeResponse {
        let path = r.url().split_once("/v1/").map_or("", |(_, p)| p).split('?').next().unwrap_or("").to_string();
        match path.as_str() {
            "prices" | "billing_portal/configurations" if r.method() == "GET" => {
                client::response().json(json!({ "data": [] }))
            }
            "subscriptions/sub_1" => {
                client::response().json(json!({ "id": "sub_1", "default_payment_method": "pm_1" }))
            }
            "invoices" => client::response().json(json!({ "id": "in_1", "status": "draft" })),
            "invoices/in_1/finalize" => client::response().json(json!({ "id": "in_1", "status": "open" })),
            // Stripe charged the card, but the answer never arrived.
            "invoices/in_1/pay" => client::response().status(504).json(json!({ "error": { "message": "timeout" } })),
            "invoices/in_1" => client::response().json(json!({ "id": "in_1", "status": "paid" })),
            _ => client::response().json(json!({ "id": format!("x_{}", path.replace('/', "_")) })),
        }
    });
    CreditsRanOut { organization_id: org }.dispatch().await?;
    assert_eq!(balance(org).await?, 500_000, "the pack it paid for");
    assert_eq!(posts_to(&fake, "invoices/in_1/void"), 0, "a paid invoice isn't voided");
    let paused: Option<bool> =
        db::query!("SELECT reloads_paused_at IS NOT NULL FROM organizations WHERE id = {org}").scalar().await?;
    assert_eq!(paused, Some(false), "a timeout isn't a declined card");
    Ok(())
}

/// A receiving build of `org`'s new project, with its project token.
async fn receiving_build(app: &Application, org: i64) -> laravel::Result<(String, String)> {
    let organization = app::models::Organization::find_or_fail(org).await?;
    let project = fixtures::project(&organization, "web").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    let created = app
        .post("/api/v1/builds")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "commit": "c1", "branch": "main", "parent_commits": [] }))
        .await;
    created.assert_ok();
    let pid = created.json()["id"].as_str().expect("the build's id").to_string();
    Ok((token, pid))
}

/// Finalizing a build of an organization out of credits never waits on Stripe: with an automatic pack possible the
/// build stays processing and its job buys the pack; without one it fails at once, as before (sc-9146).
#[laravel::test(app = with_stripe_key)]
async fn finalizing_leaves_the_automatic_pack_to_the_job(app: Application) -> laravel::Result<()> {
    let jobs = laravel::queue::fake();
    let fake = stripe(true);
    let org = team_out_of_credits("acme", 2).await?;
    let (token, pid) = receiving_build(&app, org).await?;
    let finalized = app
        .post(format!("/api/v1/builds/{pid}/finalize"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "allow_empty": true }))
        .await;
    finalized.assert_ok().assert_json_path("state", "processing");
    assert!(
        fake.sent().is_empty(),
        "the request called Stripe: {:?}",
        fake.sent().iter().map(|r| r.url().to_string()).collect::<Vec<_>>()
    );
    assert_eq!(jobs.pushed::<app::jobs::process_build::ProcessBuild>().len(), 1, "the job buys the pack");

    db::query!("UPDATE organizations SET auto_reload_packs = 0 WHERE id = {org}").update().await?;
    let created = app
        .post("/api/v1/builds")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "commit": "c2", "branch": "main", "parent_commits": [] }))
        .await;
    let pid = created.json()["id"].as_str().expect("the build's id").to_string();
    let finalized = app
        .post(format!("/api/v1/builds/{pid}/finalize"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "allow_empty": true }))
        .await;
    finalized.assert_ok().assert_json_path("state", "failed");
    let error = finalized.json()["error"].as_str().unwrap_or_default().to_string();
    assert!(error.contains("no pack credits left"), "{error}");
    Ok(())
}
