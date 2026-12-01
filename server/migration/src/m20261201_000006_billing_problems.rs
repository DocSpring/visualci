//! Billing problems: a failed payment's message for the billing page, and a pause on automatic reloads until the card
//! is fixed.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000006_billing_problems"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE organizations ADD COLUMN billing_problem TEXT, \
                   ADD COLUMN reloads_paused_at TIMESTAMPTZ; \
                 CREATE UNIQUE INDEX organizations_stripe_customer_id ON organizations (stripe_customer_id) \
                   WHERE stripe_customer_id IS NOT NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP INDEX IF EXISTS organizations_stripe_customer_id; \
                 ALTER TABLE organizations DROP COLUMN billing_problem, DROP COLUMN reloads_paused_at;",
            )
            .await?;
        Ok(())
    }
}
