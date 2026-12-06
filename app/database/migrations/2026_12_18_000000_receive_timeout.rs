//! A project's receive timeout (sc-8896): how many minutes a CI build may go without an upload before VisualCI closes
//! it as timed out (`builds.error_code = 'timed_out'`), so a build whose CI job died never sits in receiving. 60 by
//! default, 10 to 360. Local builds keep their own hour. Builds the old hour-long sweep failed get the same error code,
//! so filters and checks treat them alike.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN receive_timeout_minutes integer NOT NULL DEFAULT 60
  CONSTRAINT projects_receive_timeout_minutes_range CHECK (receive_timeout_minutes BETWEEN 10 AND 360);
UPDATE builds SET error_code = 'timed_out'
 WHERE state = 'failed' AND error_code IS NULL
   AND error = 'Nothing arrived for this build for an hour, so VisualCI gave up on it: the CI job most likely stopped (or failed) before `visualci build finalize`. Re-run the job to send a new build.';
";
