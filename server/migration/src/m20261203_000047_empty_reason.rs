//! Why a build was finished with no snapshots of its own on purpose (`builds.empty_reason`, "inputs unchanged" for a
//! CI run that skipped a suite's jobs), shown in its summary with the build its baseline came from.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261203_000047_empty_reason"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE builds ADD COLUMN empty_reason TEXT;").await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE builds DROP COLUMN empty_reason;").await?;
        Ok(())
    }
}
