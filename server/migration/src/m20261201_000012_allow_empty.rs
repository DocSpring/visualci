//! A build that was sent no snapshots fails, unless it was finalized with `allow_empty` (an empty build on purpose).
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000012_allow_empty"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared("ALTER TABLE builds ADD COLUMN allow_empty BOOLEAN NOT NULL DEFAULT false;")
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE builds DROP COLUMN allow_empty;").await?;
        Ok(())
    }
}
