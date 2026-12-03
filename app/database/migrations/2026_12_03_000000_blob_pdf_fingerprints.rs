//! A PDF blob's fingerprint (sc-8999), as the renderer computes it from the file in its sandbox: a client may send only
//! a file's SHA-256, and a later run that sends the same file is matched by its hash with no upload.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE blobs ADD COLUMN pdf_fingerprint text").unprepared().await?;
    Ok(())
}
