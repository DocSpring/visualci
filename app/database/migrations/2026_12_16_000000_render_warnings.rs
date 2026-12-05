//! Render warnings (sc-10019): what the renderer drew differently from the PDF as written, for a document it drew
//! anyway (form fields whose default appearance, /DA, was missing or unusable). NULL for a render without any. Shown
//! with each snapshot drawn by the render, where its error would be.
//!
//! `renderer_update`: a render that draws a base's PDF again only because VisualCI's renderer version changed (the
//! same engine and DPI). The build that queued it isn't charged for its pages.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE renders ADD COLUMN warning text;
ALTER TABLE renders ADD COLUMN renderer_update boolean NOT NULL DEFAULT false;
";
