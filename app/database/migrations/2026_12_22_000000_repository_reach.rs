//! GitHub's latest answer for each linked repository through its installation (its path, and its collaborators with
//! their permission), so the hourly sync asks only about the repositories due and stops at a deadline
//! (`forge::reach`, VISUALCI-PROD-SERVER-B). `path` and `collaborators` are null when the installation can't see the
//! repository or list its collaborators; `stale_at` is when a webhook said its collaborators may have changed.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE repository_reach (
  repository_id text NOT NULL,
  installation text NOT NULL,
  path text,
  collaborators jsonb,
  checked_at timestamp with time zone NOT NULL,
  stale_at timestamp with time zone,
  PRIMARY KEY (repository_id, installation)
);
";
