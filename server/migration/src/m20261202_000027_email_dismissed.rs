//! A failed email stays a problem (`/status` `emails_failed_unresolved`) until staff retry it or dismiss it as handled.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000027_email_dismissed"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE emails ADD COLUMN dismissed_at TIMESTAMPTZ; \
                 CREATE INDEX emails_failed ON emails (id) WHERE state = 'failed' AND dismissed_at IS NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE emails DROP COLUMN dismissed_at;").await?;
        Ok(())
    }
}
