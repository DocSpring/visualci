//! A page whose images differ only inside an ignore rule's masked areas (`region`, `rects`; sc-9018) has the state
//! `masked`: like `within_threshold`, it doesn't make its snapshot changed.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE snapshot_pages DROP CONSTRAINT snapshot_pages_state_check; \
         ALTER TABLE snapshot_pages ADD CONSTRAINT snapshot_pages_state_check CHECK (state = ANY (ARRAY['unchanged', \
         'changed', 'ignored', 'variant', 'within_threshold', 'masked']))",
    )
    .unprepared()
    .await?;
    Ok(())
}
