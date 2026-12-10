//! A gallery version keeps each image's title and description from visualci.yml's `gallery.entries` as they were when
//! it was released, so its manifest shows them as the version did.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE gallery_version_items ADD COLUMN title text, ADD COLUMN description text;
";
