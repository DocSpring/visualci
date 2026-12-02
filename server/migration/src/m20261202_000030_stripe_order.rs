//! Stripe events arrive in any order and are retried for days, so an organization records when the subscription event
//! it last applied was created (`stripe_event_at`), and older ones are ignored: a late "active" can't undo a
//! cancellation. A pack's credits are added once per payment, even when the reload and its `invoice.paid` webhook race:
//! a purchase's reference is unique in its organization.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000030_stripe_order"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE organizations ADD COLUMN stripe_event_at TIMESTAMPTZ;
                 CREATE UNIQUE INDEX credit_transactions_purchase_once
                   ON credit_transactions (organization_id, reference) WHERE kind = 'purchase';",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP INDEX credit_transactions_purchase_once;
                 ALTER TABLE organizations DROP COLUMN stripe_event_at;",
            )
            .await?;
        Ok(())
    }
}
