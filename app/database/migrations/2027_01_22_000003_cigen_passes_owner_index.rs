//! The account page's index on `cigen_passes` (sc-9205): each owner's passes by repository. Built with `CREATE INDEX
//! CONCURRENTLY` outside a transaction, so runs carry on recording passes meanwhile. A build that fails part-way leaves
//! an invalid index, so a run again drops it first rather than skipping it.

use laravel::db::AnyConnection;

const DROP_PART_BUILT: &str = r"
-- squawk-ignore require-lock-timeout
DROP INDEX CONCURRENTLY IF EXISTS cigen_passes_owner_repository;
";

const INDEX: &str = r"
-- squawk-ignore require-lock-timeout
CREATE INDEX CONCURRENTLY IF NOT EXISTS cigen_passes_owner_repository ON cigen_passes (owner_id, repository_id);
";

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    db.query(DROP_PART_BUILT).unprepared().await?;
    db.query(INDEX).unprepared().await?;
    Ok(())
}
