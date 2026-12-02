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
