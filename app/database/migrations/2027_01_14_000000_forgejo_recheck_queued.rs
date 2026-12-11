//! When an identity's hourly Forgejo access recheck was queued (`identities.access_recheck_queued_at`), cleared when it
//! has run: the hourly sync doesn't queue another while one is still waiting, so a slow Codeberg can't pile them up.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE identities ADD COLUMN access_recheck_queued_at timestamptz;
";
