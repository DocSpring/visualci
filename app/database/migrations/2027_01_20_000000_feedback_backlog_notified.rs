//! `feedback.received` (`domain::feedback_events`) sends each report not yet delivered, and its heartbeat fails on
//! one that has waited 10 minutes. The 45 reports sent before it (4 to 10 Dec 2026) were triaged by hand on 13 Dec,
//! with the staff tools: they're marked notified when they arrived (ids 1 to 45, production's whole backlog), so the
//! first run doesn't send them all again. A report sent after them is left for the event.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
UPDATE feedback SET notified_at = created_at WHERE notified_at IS NULL AND id <= 45;
";
