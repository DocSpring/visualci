//! A staff grant of open source (the admin MCP's `set_open_source_granted`): a project whose licence the check can't
//! read word for word (zint's LICENSE, free prose naming BSD and GPL) counts while its repository is public, with the
//! reason, who granted it and when. Staff withdrawal (`open_source_withdrawn`) still wins.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects
  ADD COLUMN open_source_granted_reason text,
  ADD COLUMN open_source_granted_by bigint,
  ADD COLUMN open_source_granted_at timestamptz;
";
