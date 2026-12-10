//! When a project's own GitLab access token expires (sc-12318), as GitLab said when it was linked: its settings show
//! it, and its organization's admins are told before it does.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN forge_token_expires_on date, ADD COLUMN forge_token_warned_on date;
";
