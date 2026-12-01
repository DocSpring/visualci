//! Warnings about a build's settings: a ci_mode visualci.yml can't loosen, ignore rules that matched nothing.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000003_build_warnings"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE builds ADD COLUMN IF NOT EXISTS warnings JSONB NOT NULL DEFAULT '[]'")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("ALTER TABLE builds DROP COLUMN IF EXISTS warnings").await?;
        Ok(())
    }
}
