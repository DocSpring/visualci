//! When review reminders arrived on this database (`notify::review_reminders`): a build that finished before then never
//! gets one, so the first run after an upgrade doesn't remind everyone of every build that had waited, up to three days
//! old. The migrations table records no times, so this keeps its own: one row, set when the migration runs.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE review_reminders_started (started_at timestamptz NOT NULL DEFAULT now());
INSERT INTO review_reminders_started (started_at) VALUES (now());
";
