//! A CI build finalized with no snapshots, on a commit an earlier build of its suite already compared (a rerun of only
//! the failed jobs: sc-9044), follows that build: `covered_by_build_id` names it, and the empty build shows its result.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE builds ADD COLUMN covered_by_build_id bigint REFERENCES builds(id) ON DELETE SET NULL; \
         CREATE INDEX builds_covered_by_idx ON builds USING btree (covered_by_build_id) \
           WHERE covered_by_build_id IS NOT NULL",
    )
    .unprepared()
    .await?;
    Ok(())
}
