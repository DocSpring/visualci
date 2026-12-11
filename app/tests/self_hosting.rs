//! A self-hosted server (`VISUALCI_SELF_HOSTED`, sc-12363): no billing. Every organization is on the unlimited
//! Self-hosted plan, payments are off even with Stripe settings left in, and checkout is refused.

use app::domain::credits;
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

fn self_hosted() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_SELF_HOSTED", "true"),
            // Left over from a copied .env: ignored, since a self-hosted server takes no payments
            ("VISUALCI_STRIPE_SECRET_KEY", "sk_test_x"),
            ("VISUALCI_APP_URL", "https://app.visualci.test"),
        ])
        .create()
}

#[laravel::test(app = self_hosted)]
async fn every_organization_is_unlimited_and_nothing_is_billed(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    credits::spend(org.id, 40_000, "build", Some("build web/1: 40000 snapshots checked"), None, None).await?;
    let usage = credits::usage(&org).await?;
    assert_eq!(usage["plan"]["id"], "self_hosted");
    assert_eq!(usage["unlimited"], true);
    assert_eq!(usage["out_of_credits"], false, "past Free's 25,000 and still building");

    app.get("/api/ui/billing/plans").await.assert_ok().assert_json_path("stripe_enabled", false);
    let admin = create!(app::models::User {
        pid: laravel::str::uuid7(),
        name: "Admin",
        email: "admin@example.com",
        staff: false
    })
    .await?;
    let (org_id, user_id) = (org.id, admin.id);
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org_id}, {user_id}, 'admin', 'created', now(), now())"
    )
    .insert()
    .await?;
    app.post("/api/ui/orgs/acme/billing/checkout")
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(serde_json::json!({ "plan": "team" }))
        .await
        .assert_status(400);
    Ok(())
}
