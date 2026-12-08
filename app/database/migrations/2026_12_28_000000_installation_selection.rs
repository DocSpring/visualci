//! Whether an installation of the GitHub App covers all of its account's repositories or only those picked on GitHub
//! (sc-11286): the repository picker ticks the picked ones, so nobody picks the same repositories twice. Null until a
//! sign-in or a webhook says.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE github_installations ADD COLUMN repository_selection text;
";
