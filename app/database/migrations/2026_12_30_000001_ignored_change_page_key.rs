//! One ignored change per page: the key `2026_12_30_000000_ignored_change_pages` took off, with the page added. Built
//! with `CREATE UNIQUE INDEX CONCURRENTLY` outside a transaction, so page reviews go on meanwhile; `IF NOT EXISTS`
//! lets a run that stopped part-way run again.

use laravel::db::AnyConnection;

const KEY: &str = r"
-- squawk-ignore require-lock-timeout
CREATE UNIQUE INDEX CONCURRENTLY IF NOT EXISTS ignored_changes_page_key
  ON ignored_changes USING btree (project_id, name, platform, page_index, fingerprint);
";

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    db.query(KEY).unprepared().await?;
    Ok(())
}
