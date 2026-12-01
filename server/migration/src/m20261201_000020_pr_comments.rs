//! VisualCI's one comment per pull request (sc-8566): which forge comment it is, so each update edits it.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000020_pr_comments"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE pr_comments (
                   id BIGSERIAL PRIMARY KEY,
                   project_id BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
                   pr_number INTEGER NOT NULL,
                   forge_comment_id TEXT NOT NULL,
                   body_sha256 TEXT,
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   UNIQUE (project_id, pr_number)
                 );",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("DROP TABLE pr_comments;").await?;
        Ok(())
    }
}
