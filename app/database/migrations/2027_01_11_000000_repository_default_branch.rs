//! A project's default branch follows its repository's: `repository_default_branch` is the branch the forge last named
//! as the repository's default, so a later change moves only projects still on the old one (an owner who picked another
//! branch on purpose stays on it). Projects started on `main` whatever the repository's default, so antvis/l7's
//! builds on `v3` weren't its default branch's. The daily GitHub check and the hourly GitLab sync fill it in.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN repository_default_branch text;
";
