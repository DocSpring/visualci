//! VisualCI's pull request comment, only when something changed: with `comment_when_unchanged` off (the default), a
//! pull request whose builds are all unchanged gets no comment (its VisualCI check still passes), so nobody's inbox
//! fills with "nothing changed". A comment already there keeps being edited.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261203_000049_comment_when_unchanged"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE projects ADD COLUMN comment_when_unchanged BOOLEAN NOT NULL DEFAULT false;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE projects DROP COLUMN comment_when_unchanged;").await?;
        Ok(())
    }
}
