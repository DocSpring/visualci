//! Which CI job, and which attempt of it, sent each snapshot and closed each build (sc-12987,
//! `domain::ci_jobs`): a later attempt of the same job replaces what its earlier attempt sent, and reopens the build it
//! closed. Null wherever the request didn't say (every row before this, older CLIs, agents).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE snapshots ADD COLUMN sent_by_job TEXT, ADD COLUMN sent_by_attempt TEXT;
ALTER TABLE builds ADD COLUMN aborted_by_job TEXT, ADD COLUMN aborted_by_attempt TEXT;
";
