//! Outside a transaction, so nothing here blocks the renderers' claims and reports: the state check
//! `2026_12_16_010000_render_reports` added unchecked is validated (a SHARE UPDATE EXCLUSIVE lock, which lets writes
//! through), and the `renders_queue` partial index is rebuilt to cover `verifying` with `CREATE INDEX CONCURRENTLY`.
//! Each statement runs on its own (Postgres refuses the concurrent ones inside a transaction block, which a
//! multi-statement string would be). The index is built under a new name and swapped in, so a run that stopped
//! part-way can run again.

use laravel::db::AnyConnection;

const STEPS: [&str; 5] = [
    "ALTER TABLE renders VALIDATE CONSTRAINT renders_state_check",
    "DROP INDEX CONCURRENTLY IF EXISTS renders_queue_next",
    "CREATE INDEX CONCURRENTLY renders_queue_next ON renders USING btree (state, id) \
     WHERE (state = ANY (ARRAY['queued'::text, 'rendering'::text, 'verifying'::text]))",
    "DROP INDEX CONCURRENTLY IF EXISTS renders_queue",
    "ALTER INDEX renders_queue_next RENAME TO renders_queue",
];

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    for step in STEPS {
        db.query(step).unprepared().await?;
    }
    Ok(())
}
