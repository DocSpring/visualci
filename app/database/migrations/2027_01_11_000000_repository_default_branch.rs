//! A project's default branch follows its repository's: `repository_default_branch` is the branch the forge last named
//! as the repository's default, so a later change moves only projects still on the old one (an owner who picked another
//! branch on purpose stays on it). Projects started on `main` whatever the repository's default, so antvis/l7's
//! builds on `v3` weren't its default branch's. The hourly GitLab sync fills it in, and so does the daily GitHub check:
//! every linked GitHub project is made due for it now, so the next hourly sync checks them all rather than over a day.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN repository_default_branch text;
UPDATE projects SET repository_checked_at = NULL
WHERE forge = 'github' AND repository_url IS NOT NULL AND deleted_at IS NULL;
";
