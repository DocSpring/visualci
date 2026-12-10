//! Whether a build came from a fork pull request's run without a token (`forge::fork_uploads`): its uploads used a
//! token for that build alone, and it may never be a baseline outside its pull request. Only the API's fork checks
//! read it, so it isn't on the `Build` model (see `build_history_shallow`).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE builds ADD COLUMN from_fork boolean NOT NULL DEFAULT false;
";
