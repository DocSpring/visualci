//! The branch a pull request build's pull request merges into (sc-9247): the build compares with what that branch
//! approved, and falls back to the default branch only when nothing names one.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // Never queued behind a long transaction on builds (holding every query on the table up behind it).
    tx.query("SET LOCAL lock_timeout = '5s'; ALTER TABLE builds ADD COLUMN base_branch TEXT").unprepared().await?;
    Ok(())
}
