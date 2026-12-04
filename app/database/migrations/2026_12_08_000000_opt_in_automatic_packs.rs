//! Billing audit (sc-9146, Nathan, 4 Dec 2026):
//!
//! - Automatic credit packs are opt-in: nothing extra is charged until an admin turns them on and picks a monthly
//!   limit. The default was 4 packs a month, and every organization had it without choosing it; none had a Stripe
//!   customer, so none was ever charged. All go back to off.
//! - Overrun on a plan without packs (Free) is forgiven rather than carried as a negative pack balance, which would be
//!   taken out of the first pack bought after upgrading.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE organizations ALTER COLUMN auto_reload_packs SET DEFAULT 0;
UPDATE organizations SET auto_reload_packs = 0 WHERE auto_reload_packs <> 0;
INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, reference)
    SELECT id, -credits_balance, 0, 'adjustment', 'Overrun on Free forgiven (sc-9146)'
    FROM organizations WHERE plan = 'free' AND credits_balance < 0;
UPDATE organizations SET credits_balance = 0 WHERE plan = 'free' AND credits_balance < 0;
";
