//! A GitLab project's webhook secret (sc-11967), sealed with the app key: GitLab sends it back as `X-Gitlab-Token` on
//! every delivery to `/webhooks/gitlab/{project}`. Made when an admin first sees the setup, or VisualCI adds the hook,
//! and cleared when the project is linked elsewhere. Only `forge::gitlab_webhook` reads it, so it isn't on the
//! `Project` model.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN gitlab_webhook_secret_enc text;
";
