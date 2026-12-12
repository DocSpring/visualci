//! Why a sync unlinked a project (`projects.link_lost`): the forge's app, bot or token can't reach its repository any
//! more, or its linker doesn't maintain it, said with the fix. The project page shows it until the project is linked
//! again (`forge::sync::unlink`).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN link_lost text;
";
