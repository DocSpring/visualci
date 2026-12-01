//! Comment threads pinned to pixels (sc-8565): a thread is on one snapshot (name and platform) of a project's branch,
//! so it follows the branch's newer builds, at a point, a box or the whole image of a page's base or head side.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000022_comments"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE comment_threads (
                   id BIGSERIAL PRIMARY KEY,
                   pid UUID NOT NULL UNIQUE,
                   project_id BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
                   branch TEXT NOT NULL,
                   snapshot_name TEXT NOT NULL,
                   platform TEXT NOT NULL DEFAULT '',
                   page INTEGER,
                   side TEXT NOT NULL DEFAULT 'head' CHECK (side IN ('base', 'head')),
                   anchor JSONB NOT NULL DEFAULT '{\"kind\": \"image\"}',
                   build_id BIGINT REFERENCES builds(id) ON DELETE SET NULL,
                   resolved_at TIMESTAMPTZ,
                   resolved_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
                 );
                 CREATE INDEX comment_threads_open ON comment_threads (project_id, branch, snapshot_name, platform)
                   WHERE resolved_at IS NULL;
                 CREATE TABLE comments (
                   id BIGSERIAL PRIMARY KEY,
                   pid UUID NOT NULL UNIQUE,
                   thread_id BIGINT NOT NULL REFERENCES comment_threads(id) ON DELETE CASCADE,
                   user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
                   author_kind TEXT NOT NULL CHECK (author_kind IN ('person', 'agent')),
                   agent TEXT,
                   body TEXT NOT NULL,
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
                 );
                 CREATE INDEX comments_thread ON comments (thread_id, id);",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("DROP TABLE comments; DROP TABLE comment_threads;").await?;
        Ok(())
    }
}
