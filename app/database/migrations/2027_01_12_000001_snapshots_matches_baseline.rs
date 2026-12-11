//! The approval a matching change matched (`domain::matching::mark`): its baseline row, which `domain::matched::settle`
//! approves a pull request's build's change with. Written by the server only, beside `matches_build_id`; a snapshot's
//! `meta` is the uploader's, so it can't hold it. No foreign key: settling joins the row by id, checked against the
//! build's project and the matched build, and a row gone since settles nothing.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE snapshots ADD COLUMN matches_baseline_id bigint;
";
