//! GitLab memberships: a membership's source can be `gitlab`.
//!
//! GitLab has no app installations, so VisualCI can't always create a project's webhook itself (its bot needs to be a
//! Maintainer). `forge_webhook_at` records when the project's webhook last delivered a verified event (or when VisualCI
//! created it), so the project page can say it's working or show how to add it.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000023_gitlab"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE projects ADD COLUMN forge_webhook_at TIMESTAMPTZ;
                 ALTER TABLE memberships DROP CONSTRAINT memberships_source_check,
                   ADD CONSTRAINT memberships_source_check
                     CHECK (source IN ('created', 'invite', 'staff', 'github', 'gitlab'));",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE projects DROP COLUMN forge_webhook_at;
                 DELETE FROM memberships WHERE source = 'gitlab';
                 ALTER TABLE memberships DROP CONSTRAINT memberships_source_check,
                   ADD CONSTRAINT memberships_source_check CHECK (source IN ('created', 'invite', 'staff', 'github'));",
            )
            .await?;
        Ok(())
    }
}
