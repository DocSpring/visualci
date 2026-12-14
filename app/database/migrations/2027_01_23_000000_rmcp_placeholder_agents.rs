//! Reviews, comments and the rest recorded rmcp's own name and version as their agent ("rmcp 3.12.0") when an MCP
//! client called a tool without `initialize`: rmcp's stateless mode gives such a request `Implementation::default()` as
//! its client, which names no agent. `via()` now ignores it. This clears the ones already recorded, so a page reads
//! "Approved by Ada" or the token's name, not "rmcp 3.12.0 for Ada".

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
UPDATE reviews SET agent = NULL WHERE agent ~ '^rmcp [0-9]+\.[0-9]+\.[0-9]+$';
UPDATE comments SET agent = NULL WHERE agent ~ '^rmcp [0-9]+\.[0-9]+\.[0-9]+$';
UPDATE variants SET created_agent = NULL WHERE created_agent ~ '^rmcp [0-9]+\.[0-9]+\.[0-9]+$';
UPDATE ignored_changes SET created_agent = NULL WHERE created_agent ~ '^rmcp [0-9]+\.[0-9]+\.[0-9]+$';
UPDATE comment_threads SET resolved_agent = NULL WHERE resolved_agent ~ '^rmcp [0-9]+\.[0-9]+\.[0-9]+$';
";
