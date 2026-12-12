//! Outside a transaction, so it doesn't block writes: the page state check `2027_01_19_000000_not_compared_pages` added
//! unchecked is validated (a SHARE UPDATE EXCLUSIVE lock, which lets reads and writes go on). Validating a constraint
//! that's already valid does nothing, so a run that stopped can run again.

use laravel::db::AnyConnection;

const VALIDATE: &str = r"
-- squawk-ignore require-lock-timeout, prefer-robust-stmts
ALTER TABLE snapshot_pages VALIDATE CONSTRAINT snapshot_pages_state_check;
";

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    db.query(VALIDATE).unprepared().await?;
    Ok(())
}
