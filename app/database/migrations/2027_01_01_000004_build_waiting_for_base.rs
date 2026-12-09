//! The base branch's build a pull request's build is waiting for before it's compared (`processing::merges`, #575):
//! `/status` counts those builds apart from the ones being processed, and their check says what they wait for. Null
//! when it isn't waiting. A plain nullable column, no foreign key: it's only read while that build is still unfinished.
//! `waited_until`: when it last stopped waiting, so `/status` measures its processing time from then, not from its
//! finalize (a 13-minute wait isn't 13 minutes of processing). Only `/status` reads it, so it isn't on the `Build` model:
//! every field there makes the futures that hold a build larger, and the deepest tests' stacks overflow.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE builds ADD COLUMN waiting_for_build_id bigint, ADD COLUMN waited_until timestamptz;
";
