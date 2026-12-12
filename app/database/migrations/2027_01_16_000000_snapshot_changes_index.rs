//! A snapshot's history page (sc-12364) lists the builds that changed, added or removed it, newest first: an index of
//! those rows by name and platform, so it reads them without scanning every snapshot. Outside a transaction, built
//! with `CREATE INDEX CONCURRENTLY` so builds keep writing snapshots. A run that stopped part-way leaves an invalid
//! index: it's dropped first, so the migration can run again.

use laravel::db::AnyConnection;

const DROP: &str = r"
-- squawk-ignore require-lock-timeout, prefer-robust-stmts
DROP INDEX CONCURRENTLY IF EXISTS snapshots_changes_by_name;
";

const CREATE: &str = r"
-- squawk-ignore require-lock-timeout, prefer-robust-stmts
CREATE INDEX CONCURRENTLY IF NOT EXISTS snapshots_changes_by_name ON snapshots USING btree (name, platform, build_id DESC)
  WHERE state IN ('added', 'changed', 'removed');
";

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    db.query(DROP).unprepared().await?;
    db.query(CREATE).unprepared().await?;
    Ok(())
}
