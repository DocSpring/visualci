//! The credit ledger.

use app::domain::credits;
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

#[laravel::test]
async fn purchased_packs_are_credited_once_per_reference(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    assert!(credits::add_purchased_credits(org.id, 500, "in_123").await?);
    assert!(!credits::add_purchased_credits(org.id, 500, "in_123").await?, "the same invoice again adds nothing");
    assert_eq!(credits::add_credits(org.id, -100, "adjustment", None).await?, 400);
    let id = org.id;
    let rows: Option<i64> =
        db::query!("SELECT COUNT(*) FROM credit_transactions WHERE organization_id = {id}").scalar().await?;
    assert_eq!(rows, Some(2));
    Ok(())
}

#[laravel::test]
async fn usage_says_the_plan_credits_and_pool(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    credits::spend(org.id, 1200, "build", Some("build web/1: 1200 snapshots checked"), None, None).await?;
    let usage = credits::usage(&org).await?;
    assert_eq!(usage["plan"]["id"], "free");
    assert_eq!(usage["credits_this_month"], 1200);
    assert_eq!(usage["included_credits"], 25_000);
    assert_eq!(usage["out_of_credits"], false);
    assert_eq!(usage["open_source"]["pool"], 1_000_000);
    Ok(())
}

#[laravel::test]
async fn usage_says_which_quotas_apply_and_which_projects_draw_on_each(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    // A newcomer sees both: it doesn't know yet which kind of project it will add
    assert_eq!(credits::usage(&org).await?["quotas"], serde_json::json!(["plan", "open_source"]));
    let open = fixtures::project(&org, "lib").await?;
    let pid = open.id;
    db::query!("UPDATE projects SET public = true, open_source = true WHERE id = {pid}").update().await?;
    let usage = credits::usage(&org).await?;
    assert_eq!(usage["quotas"], serde_json::json!(["open_source"]), "open source only: the pool alone");
    assert_eq!(usage["plan_projects"], 0);
    fixtures::project(&org, "app").await?;
    let usage = credits::usage(&org).await?;
    assert_eq!(usage["quotas"], serde_json::json!(["plan", "open_source"]));
    assert_eq!(
        usage["summary"],
        "Private projects (1 now) use the Free plan: 0 of 25,000 credits this month. Open source projects (1 now) use \
         the open source pool first: 0 of 1,000,000 credits this month."
    );
    Ok(())
}
