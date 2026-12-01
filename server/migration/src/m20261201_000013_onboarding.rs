//! Onboarding: how each person heard about VisualCI (asked once after sign-up), and a dismissed setup checklist.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000013_onboarding"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE users ADD COLUMN heard_about_source TEXT, ADD COLUMN heard_about_detail TEXT, \
                   ADD COLUMN heard_about_pending BOOLEAN NOT NULL DEFAULT false; \
                 ALTER TABLE organizations ADD COLUMN setup_dismissed_at TIMESTAMPTZ;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE users DROP COLUMN heard_about_source, DROP COLUMN heard_about_detail, \
                   DROP COLUMN heard_about_pending; \
                 ALTER TABLE organizations DROP COLUMN setup_dismissed_at;",
            )
            .await?;
        Ok(())
    }
}
