//! The base branch's build a pull request's build is waiting for before it's compared (`processing::merges`, #575):
//! `/status` counts those builds apart from the ones being processed, and their check says what they wait for. Null
//! when it isn't waiting. A plain nullable column, no foreign key: it's only read while that build is still unfinished.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE builds ADD COLUMN waiting_for_build_id bigint;
";
