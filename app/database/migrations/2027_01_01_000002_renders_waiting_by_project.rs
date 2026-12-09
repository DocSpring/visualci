//! An index of the renders waiting or being drawn by project, covering what a claim checks (state, renderer,
//! attempts, claimed_at), so a claim visits one entry per project waiting rather than every waiting render
//! (`domain::renders::claim`: 5 ms with 40,000 waiting across 50 organizations, where reading them all took 100 ms);
//! and by the build that made them, so a claim finds each waiting build's oldest render in one entry rather than
//! reading every render waiting in its project (40,000 in one project took 400 ms). It leads with the build, not the
//! project: one led by the project too was picked for the project's oldest render, and sorted all 40,000.
//! Built with `CREATE INDEX CONCURRENTLY` outside a transaction, so claims go on meanwhile; a build that stopped
//! part-way leaves an invalid index, dropped first by a run again.

use laravel::db::AnyConnection;

const STEPS: [&str; 4] = [
    "-- squawk-ignore require-lock-timeout\nDROP INDEX CONCURRENTLY IF EXISTS renders_waiting_by_project",
    "-- squawk-ignore require-lock-timeout\nCREATE INDEX CONCURRENTLY IF NOT EXISTS renders_waiting_by_project ON renders USING btree (project_id, id) \
     INCLUDE (state, renderer, attempts, claimed_at) \
     WHERE (state = ANY (ARRAY['queued'::text, 'rendering'::text]))",
    "-- squawk-ignore require-lock-timeout\nDROP INDEX CONCURRENTLY IF EXISTS renders_waiting_by_build",
    "-- squawk-ignore require-lock-timeout\nCREATE INDEX CONCURRENTLY IF NOT EXISTS renders_waiting_by_build ON renders USING btree \
     (made_by_build_id, id) INCLUDE (state, renderer, attempts, claimed_at) \
     WHERE (state = ANY (ARRAY['queued'::text, 'rendering'::text]))",
];

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    for step in STEPS {
        db.query(step).unprepared().await?;
    }
    Ok(())
}
