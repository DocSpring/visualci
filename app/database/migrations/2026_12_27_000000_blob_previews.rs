//! What shows for an image before it loads (sc-10575): its average colour (`#rrggbb`, over white where transparent)
//! and a ThumbHash (standard padded base64), worked out from its pixels the first time they're decoded
//! (`domain::blobs`), and for older images by the previews job (`jobs::blob_previews`). Both empty: the file couldn't
//! be read, so it isn't tried again.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE blobs ADD COLUMN color text, ADD COLUMN thumbhash text;
";
