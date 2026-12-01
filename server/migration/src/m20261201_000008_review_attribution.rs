use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// Who made a review besides the user: the OAuth app it came through (`client_name`, "Claude Code") and the agent
/// that sent it (`agent`: the MCP client's own name and version, or an `X-Agent` header such as one Executor sends per
/// session).
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared("ALTER TABLE reviews ADD COLUMN client_name TEXT, ADD COLUMN agent TEXT;")
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared("ALTER TABLE reviews DROP COLUMN client_name, DROP COLUMN agent;")
            .await?;
        Ok(())
    }
}
