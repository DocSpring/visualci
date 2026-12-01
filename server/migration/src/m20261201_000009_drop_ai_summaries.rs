//! VisualCI never runs a model: the customer's own agent reads the diffs over MCP. The AI summary columns go.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000009_drop_ai_summaries"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE projects DROP COLUMN ai_summaries; \
                 ALTER TABLE builds DROP COLUMN summary; \
                 ALTER TABLE snapshots DROP COLUMN summary;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE projects ADD COLUMN ai_summaries BOOLEAN NOT NULL DEFAULT false; \
                 ALTER TABLE builds ADD COLUMN summary TEXT; \
                 ALTER TABLE snapshots ADD COLUMN summary TEXT;",
            )
            .await?;
        Ok(())
    }
}
