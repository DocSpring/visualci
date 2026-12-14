//! A comment by an agent that gave no name stored the page's wording, "an agent", as the agent's name, so an MCP
//! reader saw `author.agent: "an agent"` as if the agent were called that. `author_kind` says an agent wrote it, and
//! the name is now null when there's none, as reviews already store it. The page still shows "An agent".

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
UPDATE comments SET agent = NULL WHERE author_kind = 'agent' AND agent = 'an agent';
";
