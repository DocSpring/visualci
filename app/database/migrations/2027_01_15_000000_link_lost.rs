//! Why a project was unlinked (`projects.link_lost`): the forge's app, bot or token can't reach its repository any
//! more, or its linker doesn't maintain it, said with the fix, and the reason (`link_lost_reason`) that picks the fix's
//! link. The project page shows it until the project is linked again (`forge::link_lost`).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN link_lost text, ADD COLUMN link_lost_reason text;
";
