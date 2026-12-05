//! When a Team subscription set to cancel ends (sc-9146): Stripe's `current_period_end` (or `cancel_at`) while the
//! subscription is set to cancel, NULL otherwise. Team's last period stretches to it instead of a new one starting at
//! 00:00 UTC that day, hours before Stripe ends the subscription at the anchor's time of day.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE organizations ADD COLUMN team_ends_at timestamp with time zone;
";
