//! Who made a build, when a person's token made it (`builds.created_by_user_id`): a local build waits for review only
//! for the person whose run it was, never in everyone's waiting lists.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000041_build_creator"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE builds ADD COLUMN created_by_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE builds DROP COLUMN created_by_user_id;").await?;
        Ok(())
    }
}
