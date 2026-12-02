//! A linked repository's permanent ID on its forge, so a renamed or transferred repository stays linked and a new
//! repository that takes the old name doesn't. Filled in when a repository is linked, and by the hourly sync for
//! links made before.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000039_repository_id"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE projects ADD COLUMN repository_id TEXT; \
                 CREATE INDEX projects_forge_repository_id ON projects (forge, repository_id) WHERE repository_id IS NOT NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE projects DROP COLUMN repository_id;").await?;
        Ok(())
    }
}
