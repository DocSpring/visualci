//! An index of the snapshots that are documents, by build, so a project page's "has documents" check (the PDFs tab)
//! probes it once per build of the project instead of reading the whole snapshots table, every project's, when the
//! project has none (`http::ui::projects::has_documents`: about 200 ms a read of docspring/visualci's page in
//! production; 3 ms on a seeded 5,700-build project, where a scan of 855,000 snapshots took 37 to 96 ms).
//! Built with `CREATE INDEX CONCURRENTLY` outside a transaction, so uploads go on meanwhile; a build that stopped
//! part-way leaves an invalid index, dropped first by a run again.

use laravel::db::AnyConnection;

const STEPS: [&str; 2] = [
    "-- squawk-ignore require-lock-timeout\nDROP INDEX CONCURRENTLY IF EXISTS snapshots_documents_by_build",
    "-- squawk-ignore require-lock-timeout\nCREATE INDEX CONCURRENTLY IF NOT EXISTS snapshots_documents_by_build ON snapshots \
     USING btree (build_id) WHERE (kind = 'document'::text)",
];

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    for step in STEPS {
        db.query(step).unprepared().await?;
    }
    Ok(())
}
