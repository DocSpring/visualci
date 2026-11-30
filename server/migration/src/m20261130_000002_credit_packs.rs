//! Credit packs, as CircleCI sells them: on Team, credits past the monthly allowance come from prepaid packs
//! (500,000 credits for $15). `credits_balance` now holds an organization's pack credits; it's reset because the old
//! signup grants it held before plans aren't packs anyone paid for. Packs reload automatically, up to
//! `auto_reload_packs` a month; `reload_started_at` keeps two reloads from starting at once.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261130_000002_credit_packs"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE organizations \
                   ADD COLUMN auto_reload_packs INTEGER NOT NULL DEFAULT 4 \
                     CHECK (auto_reload_packs BETWEEN 0 AND 50), \
                   ADD COLUMN reload_started_at TIMESTAMPTZ; \
                 UPDATE organizations SET credits_balance = 0;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE organizations DROP COLUMN auto_reload_packs, DROP COLUMN reload_started_at;",
            )
            .await?;
        Ok(())
    }
}
