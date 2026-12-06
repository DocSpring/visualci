//! Narrow gallery screenshots get a thumbnail too: a WebP at their own size when it's small enough to be worth it
//! (`domain::gallery_thumbs::make`). A row without a thumbnail recorded that none could be made under the old rule,
//! which never made one for a narrow shot whose width wasn't known yet, so those rows go: the next sync tries each
//! again, and records once more the ones that still can't have one (too tall for WebP, or not an image).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
DELETE FROM gallery_thumbnails WHERE thumb_sha256 IS NULL;
";
