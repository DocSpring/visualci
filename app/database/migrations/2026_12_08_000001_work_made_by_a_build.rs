//! A render or diff records the build that made it, and that build alone pays for it (sc-9146). Charges used to
//! count the renders and diffs created after the build was, comparing the app's clock with the database's: two builds
//! of one project running at once both paid for one shared render, and in tests (one transaction, so every row is
//! stamped with its start) nothing was ever charged for one. Rows from before stay NULL: work already charged.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE renders ADD COLUMN made_by_build_id BIGINT;
ALTER TABLE diffs ADD COLUMN made_by_build_id BIGINT;
";
