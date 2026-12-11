//! A repository whose daily check errors (GitHub down for it, the App's access gone) is recorded, so it's retried with
//! a backoff instead of heading every hourly run: `repository_check_failed_since` is when its failures began (cleared by
//! a check that answers), `repository_check_attempted_at` when it was last tried.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN repository_check_failed_since timestamptz;
ALTER TABLE projects ADD COLUMN repository_check_attempted_at timestamptz;
";
