//! The screenshots' organization out of credits: Studio, on the Team plan, with this month's 1,000,000 credits used
//! and no pack credits, so its billing page shows the notice that new builds aren't compared
//! (`app/billing/out-of-credits`).
//! Grace is its admin, so Ada's organization lists, in most of the screenshots, stay as they are.

use laravel::db;

use super::{seed_org, seed_project};

pub(super) async fn seed(admin: i64) -> laravel::Result<()> {
    let org = seed_org("studio", "Studio", admin).await?;
    let site = seed_project(&org, "site", "Site").await?;
    let (org_id, project_id) = (org.id, site.id);
    db::query!(
        "UPDATE organizations SET plan = 'team', stripe_customer_id = 'cus_seed_studio', \
           stripe_subscription_id = 'sub_seed_studio', credits_balance = 0 WHERE id = {org_id}"
    )
    .update()
    .await?;
    // The month's usage in one transaction (the seed dates every transaction 15 November, before its clock)
    db::query!(
        "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, reference, project_id) \
         VALUES ({org_id}, -1000000, 0, 'render', 'Screenshots: the month used up', {project_id})"
    )
    .insert()
    .await?;
    Ok(())
}
