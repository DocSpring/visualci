//! What a refunded or disputed charge has settled (sc-9146): the share of its purchase's credits refunded so far, and
//! whether a dispute is open. Each event moves these and takes back only the difference, so a retry takes nothing,
//! and credits that were already spent when a refund came are forgiven once rather than taken from a later pack.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE credit_reversals (
    charge_id TEXT PRIMARY KEY,
    organization_id BIGINT NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    purchase_reference TEXT NOT NULL,
    refunded_credits BIGINT NOT NULL DEFAULT 0,
    disputed BOOLEAN NOT NULL DEFAULT false,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX credit_reversals_org ON credit_reversals (organization_id);
";
