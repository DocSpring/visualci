//! Whether the CLI found its checkout shallow (`git rev-parse --is-shallow-repository`, sent as `environment_info.shallow`): the build's `parent_commits`
//! then stop where the clone does, so a branch's earlier build missing from them may only be past its edge. The branch's
//! previous build is then the newest, as for a build sent no history (`reruns::previous`), and get_build shows it.
//! Only those read it, so it isn't on the `Build` model: every field there makes the futures that hold a build larger,
//! and the deepest tests' stacks overflow.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE builds ADD COLUMN history_shallow boolean NOT NULL DEFAULT false;
";
