//! An index of the builds waiting for review by when they finished, for the review reminders' five-minute look at the
//! last three days (`notify::review_reminders::queue_due`): without it, each run read every pending build of every
//! project. Built with `CREATE INDEX CONCURRENTLY` outside a transaction, so builds go on finishing meanwhile; a build
//! that stopped part-way leaves an invalid index, dropped first by a run again.

use laravel::db::AnyConnection;

const STEPS: [&str; 2] = [
    "-- squawk-ignore require-lock-timeout\nDROP INDEX CONCURRENTLY IF EXISTS builds_waiting_since",
    "-- squawk-ignore require-lock-timeout\nCREATE INDEX CONCURRENTLY IF NOT EXISTS builds_waiting_since ON builds \
     USING btree (completed_at) WHERE (review_state = 'pending'::text AND state = 'completed'::text)",
];

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    for step in STEPS {
        db.query(step).unprepared().await?;
    }
    Ok(())
}
