//! A project is public exactly when its linked repository is (sc-12351): every live project whose repository GitHub
//! last said is public becomes public. Projects started private, so an open source project linked to a public
//! repository drew from its plan's credits instead of the open source pool until someone made it public.
//! A GitLab project's visibility is read by the hourly GitLab sync, which makes it follow.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
UPDATE projects SET public = true, updated_at = now()
WHERE repository_public AND repository_url IS NOT NULL AND NOT public AND deleted_at IS NULL;
";
