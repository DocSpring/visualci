//! Narrow gallery screenshots get a thumbnail too: a WebP at their own size when it's small enough to be worth it
//! (`domain::gallery_thumbs::make`). Each row now records the rule it was made under (`gallery_thumbs::RULE`): a row
//! without a thumbnail from an older rule, which never made one for a narrow shot, counts as not tried, so the next
//! sync tries that screenshot again. Every existing row is rule 1, and so is one the release still serving writes while
//! this one rolls out: deleting the old empty rows here instead would let that release write them straight back.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE gallery_thumbnails ADD COLUMN rule smallint NOT NULL DEFAULT 1;
";
