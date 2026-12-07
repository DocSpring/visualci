//! An encrypted PDF's structure, as the renderer reports it with a render that has no pages (sc-10569): each page's
//! size and encrypted content length, so the snapshot page can say what changed between two of them.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE renders ADD COLUMN structure jsonb;
";
