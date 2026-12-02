//! Who linked a project's repository (`linked_by`). Linking needs Maintain or Admin on it, and the hourly sync checks
//! that person still has it: otherwise someone who has lost access to a repository would keep posting VisualCI's checks
//! and pull request comments there through a link they made once.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000033_linked_by"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE projects ADD COLUMN linked_by BIGINT REFERENCES users(id) ON DELETE SET NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE projects DROP COLUMN linked_by;").await?;
        Ok(())
    }
}
