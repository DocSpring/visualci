//! A note on the `effective_snapshots` view (sc-8876): its id isn't unique. A sourced row keeps the source snapshot's
//! id, once for every build that sources its group, so joining the view on id fans out (production, 5 Dec 2026: a
//! group sourced by hundreds of builds ran the web pods out of memory). The note is on the view itself, where `\d+`
//! and anyone reading the schema see it.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
COMMENT ON VIEW effective_snapshots IS 'Every snapshot of a build: its own rows, and the rows of the groups it takes from another build, under its own build id. Its id is not unique: a sourced row keeps the source snapshot''s id, once for every build that sources its group. Join it on build_id; to read a snapshot by id (a base_snapshot_id), join snapshots instead.';
";
