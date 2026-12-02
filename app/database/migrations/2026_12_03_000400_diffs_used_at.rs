//! `diffs.used_at`: when a comparison last reused the cached diff. Retention leaves the overlay of a diff reused in the
//! last day alone, since the build reusing it isn't in the prune's keep sets.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
ALTER TABLE diffs ADD COLUMN used_at timestamp with time zone;
CREATE INDEX diffs_used_at ON diffs USING btree (used_at) WHERE used_at IS NOT NULL;
";
