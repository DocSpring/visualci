//! An index of the renders waiting or being drawn by project, covering what a claim checks (state, renderer,
//! attempts, claimed_at), so a claim visits one entry per project waiting rather than every waiting render
//! (`domain::renders::claim`: 5 ms with 40,000 waiting across 50 organizations, where reading them all took 100 ms).
//! Built with `CREATE INDEX CONCURRENTLY` outside a transaction, so claims go on meanwhile; a build that stopped
//! part-way leaves an invalid index, dropped first by a run again.

use laravel::db::AnyConnection;

const STEPS: [&str; 2] = [
    "-- squawk-ignore require-lock-timeout\nDROP INDEX CONCURRENTLY IF EXISTS renders_waiting_by_project",
    "-- squawk-ignore require-lock-timeout\nCREATE INDEX CONCURRENTLY IF NOT EXISTS renders_waiting_by_project ON renders USING btree (project_id, id) \
     INCLUDE (state, renderer, attempts, claimed_at) \
     WHERE (state = ANY (ARRAY['queued'::text, 'rendering'::text]))",
];

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    for step in STEPS {
        db.query(step).unprepared().await?;
    }
    Ok(())
}
