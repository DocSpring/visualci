//! An agent that names itself (sc-10641): many agents sharing one token pass their own name with `agent` on `review`,
//! `review_page`, `post_comment` and `resolve_comment`. A review records whether its agent named itself
//! (`agent_named`), so it reads "visualci ci for Ada" ahead of the token's name; a page's variant or ignored change and
//! a resolved thread record the agent beside their person.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE reviews ADD COLUMN agent_named boolean NOT NULL DEFAULT false;
ALTER TABLE variants ADD COLUMN created_agent text;
ALTER TABLE ignored_changes ADD COLUMN created_agent text;
ALTER TABLE comment_threads ADD COLUMN resolved_agent text;
";
