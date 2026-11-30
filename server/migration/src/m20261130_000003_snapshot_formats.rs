//! Text snapshots in several formats (plain text, JSON, HTML), each normalized before it's compared, and per-project
//! ignore rules for volatile values (JSON paths and regular expressions).
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261130_000003_snapshot_formats"
    }
}

const UP: &str = r"
-- Text snapshots: text, json or html. NULL for documents and images.
ALTER TABLE snapshots ADD COLUMN format TEXT;
UPDATE snapshots SET format = 'text' WHERE kind = 'text';
-- {json_paths: [...], text_patterns: [...]}
ALTER TABLE projects ADD COLUMN ignore_rules JSONB NOT NULL DEFAULT '{}';
";

const DOWN: &str = r"
ALTER TABLE projects DROP COLUMN ignore_rules;
ALTER TABLE snapshots DROP COLUMN format;
";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(UP).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(DOWN).await?;
        Ok(())
    }
}
