//! A bulk download's progress while its archive is built: the files written so far and the files it will hold, which
//! the API's and MCP's "still building" answers show. `files_total` is NULL until the job has counted them.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE downloads ADD COLUMN files_done integer NOT NULL DEFAULT 0;
ALTER TABLE downloads ADD COLUMN files_total integer;
";
