//! Why a change was rejected (sc-10003): `flaky` when a reviewer rejected it as flaky, otherwise null. On the review
//! (its record), and on each snapshot it rejected, which a build that carries the rejection copies
//! (`reruns::keep_rejections`). Only `domain::rejections` reads them, so neither is on its model.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE reviews ADD COLUMN reason text;
ALTER TABLE snapshots ADD COLUMN rejected_reason text;
";
