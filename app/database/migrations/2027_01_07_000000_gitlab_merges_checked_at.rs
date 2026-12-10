//! When the hourly GitLab sync last listed a project's merged merge requests (sc-11969): the next run asks for those
//! updated since a little before then, so a merge whose webhook delivery was missed still carries its approvals.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN gitlab_merges_checked_at timestamptz;
";
