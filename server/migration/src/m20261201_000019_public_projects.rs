//! A public project can be read by anyone, signed in or not (builds, snapshots, diffs), and changed only by its own
//! members. VisualCI's demo (visualci/demo) is the first.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000019_public_projects"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared("ALTER TABLE projects ADD COLUMN public BOOLEAN NOT NULL DEFAULT false;")
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE projects DROP COLUMN public;").await?;
        Ok(())
    }
}
