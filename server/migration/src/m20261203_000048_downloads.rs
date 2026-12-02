//! Bulk downloads (sc-8869): a build's images as one tar.zst, built by a worker and kept in the bucket for a day. A
//! ready download of the same build and filter from the last hour is handed out again instead of built anew.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261203_000048_downloads"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE downloads (
                   id BIGSERIAL PRIMARY KEY,
                   pid UUID NOT NULL UNIQUE,
                   build_id BIGINT NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
                   filter JSONB NOT NULL,
                   filter_key TEXT NOT NULL,
                   state TEXT NOT NULL DEFAULT 'pending',
                   object_key TEXT,
                   files INTEGER NOT NULL DEFAULT 0,
                   bytes BIGINT NOT NULL DEFAULT 0,
                   summary JSONB NOT NULL DEFAULT '{}',
                   error TEXT,
                   ready_at TIMESTAMPTZ,
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
                 );
                 CREATE INDEX downloads_build_filter ON downloads (build_id, filter_key, created_at DESC);
                 CREATE INDEX downloads_created_at ON downloads (created_at);",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("DROP TABLE downloads;").await?;
        Ok(())
    }
}
