//! How long renders take, measured: the wait in the queue and the time from claim to completion, so pricing and
//! scaling use real numbers.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000010_render_durations"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE renders ADD COLUMN completed_at TIMESTAMPTZ; \
                 ALTER TABLE renders ADD COLUMN wait_ms BIGINT; \
                 ALTER TABLE renders ADD COLUMN render_ms BIGINT; \
                 CREATE INDEX renders_by_completed_at ON renders (completed_at) WHERE completed_at IS NOT NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "DROP INDEX renders_by_completed_at; ALTER TABLE renders DROP COLUMN render_ms; \
                 ALTER TABLE renders DROP COLUMN wait_ms; ALTER TABLE renders DROP COLUMN completed_at;",
            )
            .await?;
        Ok(())
    }
}
