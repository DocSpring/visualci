//! The page state `not_compared` (sc-12360): a page that `pages` in visualci.yml leaves out and that differs from its
//! base. Like `within_tolerance`, it doesn't make its snapshot changed, but it's shown.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
-- squawk-ignore ban-drop-constraint
ALTER TABLE snapshot_pages DROP CONSTRAINT snapshot_pages_state_check;
-- Added unchecked here, under this transaction's lock; the next migration validates it outside a transaction, which
-- doesn't block writes.
ALTER TABLE snapshot_pages ADD CONSTRAINT snapshot_pages_state_check
    CHECK (state = ANY (ARRAY['unchanged'::text, 'changed'::text, 'ignored'::text, 'variant'::text,
        'within_threshold'::text, 'masked'::text, 'within_tolerance'::text, 'not_compared'::text]))
    NOT VALID;
";
