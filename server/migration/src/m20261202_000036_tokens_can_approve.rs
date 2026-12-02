//! A project can keep approving with people: with `tokens_can_approve` off, a project token (CI's) can't approve
//! changes, accept a variant or ignore a change over MCP; rejecting and commenting still work.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000036_tokens_can_approve"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared("ALTER TABLE projects ADD COLUMN tokens_can_approve BOOLEAN NOT NULL DEFAULT true;")
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE projects DROP COLUMN tokens_can_approve;").await?;
        Ok(())
    }
}
