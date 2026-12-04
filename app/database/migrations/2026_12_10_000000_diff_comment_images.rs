//! A diff's images for the pull request comment (sc-8784): the boxed page and the before and after close-ups, as
//! `{"shas": [...], "moved": bool}`. Kept on the diff, so retention keeps them with its overlay and a project's purge
//! deletes them with its diffs.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE diffs ADD COLUMN comment_images jsonb").unprepared().await?;
    Ok(())
}
