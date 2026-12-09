//! Where each also accepted version and ignored change was made (sc-11457): its build and snapshot, so the project's
//! settings link a row to the page it came from before someone removes it. Rows from before have neither and stay
//! plain text.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE variants
  ADD COLUMN build_id bigint,
  ADD COLUMN snapshot_id bigint;
ALTER TABLE ignored_changes
  ADD COLUMN build_id bigint,
  ADD COLUMN snapshot_id bigint;
";
