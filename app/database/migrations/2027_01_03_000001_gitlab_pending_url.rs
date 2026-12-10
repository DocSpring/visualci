//! A GitLab project someone added from the web app before VisualCI's bot could reach it (sc-11968): the project
//! exists, waiting for the bot's invitation, and is linked when it can reach the project. Kept apart from
//! `repository_url`, so a project nobody has shown they maintain links nothing and blocks no one else's link. Only
//! `forge::gitlab_add` and the settings read it, so it isn't on the `Project` model.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN gitlab_pending_url text;
";
