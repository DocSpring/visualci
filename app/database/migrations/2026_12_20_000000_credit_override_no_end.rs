//! A credit override may have no end date (`domain::credit_overrides`): staff raise an organization's monthly credits
//! until they change it, with no reminder, or still set a date for a temporary raise. `until` NULL means no end.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE credit_overrides ALTER COLUMN until DROP NOT NULL;
COMMENT ON COLUMN credit_overrides.until IS 'The last day it applies (UTC), inclusive; NULL: until staff change it.';
";
