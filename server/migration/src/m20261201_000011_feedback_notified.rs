//! When the team was told about each piece of feedback (an email to support@visualci.com). NULL: not yet.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000011_feedback_notified"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE feedback ADD COLUMN notified_at TIMESTAMPTZ; \
                 CREATE INDEX feedback_unnotified ON feedback (created_at) WHERE notified_at IS NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP INDEX IF EXISTS feedback_unnotified; ALTER TABLE feedback DROP COLUMN notified_at;",
            )
            .await?;
        Ok(())
    }
}
