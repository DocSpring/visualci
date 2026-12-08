//! A tolerance for how much of a page may change (`max_changed`, sc-10700): the project's (`200px` or `0.5%`, null for
//! none), and the page state `within_tolerance` for a page whose change is within it. Like `within_threshold` and
//! `masked`, it doesn't make its snapshot changed, but it's shown.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN max_changed text;
-- squawk-ignore ban-drop-constraint
ALTER TABLE snapshot_pages DROP CONSTRAINT snapshot_pages_state_check;
-- Added unchecked here, under this transaction's lock; the next migration validates it outside a transaction, which
-- doesn't block writes.
ALTER TABLE snapshot_pages ADD CONSTRAINT snapshot_pages_state_check
    CHECK (state = ANY (ARRAY['unchanged'::text, 'changed'::text, 'ignored'::text, 'variant'::text,
        'within_threshold'::text, 'masked'::text, 'within_tolerance'::text]))
    NOT VALID;
";
