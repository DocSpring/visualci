//! A diff's change, by content (`diffs.change_key`, sc-12357): a hash of each changed region's size with its old and
//! new pixels, without where the region is. A build's snapshots whose changed pages have the same keys make a group
//! the build page shows once and a review approves in one action (`domain::change_groups`). Filled after a build's
//! comparisons: empty when the diff can't have one (the size changed), null until worked out.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE diffs ADD COLUMN change_key text;
";
