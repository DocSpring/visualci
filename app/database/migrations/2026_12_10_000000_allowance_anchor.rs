//! Each subscription's own allowance period (sc-9388, Nathan, 4 Dec 2026): Team's monthly credits renew on the
//! subscription's billing day. `allowance_anchor` is the subscription's `billing_cycle_anchor` (or, until Stripe sends
//! a subscription event carrying it, when the organization moved to Team); NULL on Free and on a Team set by hand,
//! which keep calendar months. Organizations already on Team keep calendar months until their next subscription
//! event sets it.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE organizations ADD COLUMN allowance_anchor timestamp with time zone;
";
