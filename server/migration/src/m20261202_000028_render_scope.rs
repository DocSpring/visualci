//! Renders belong to a project. A render is found by the fingerprint the client declares, so sharing renders across
//! projects let one account register another's fingerprint with a PDF of its own and have the other's document
//! compared from it. Older renders have no project and are never reused.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000028_render_scope"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE renders ADD COLUMN project_id BIGINT REFERENCES projects(id) ON DELETE SET NULL;
                 ALTER TABLE renders DROP CONSTRAINT renders_source_fingerprint_renderer_key;
                 ALTER TABLE renders ADD CONSTRAINT renders_project_source_renderer
                   UNIQUE (project_id, source_fingerprint, renderer);",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE renders DROP CONSTRAINT renders_project_source_renderer;
                 DELETE FROM renders r USING renders o
                   WHERE r.source_fingerprint = o.source_fingerprint AND r.renderer = o.renderer AND r.id > o.id;
                 ALTER TABLE renders ADD CONSTRAINT renders_source_fingerprint_renderer_key
                   UNIQUE (source_fingerprint, renderer);
                 ALTER TABLE renders DROP COLUMN project_id;",
            )
            .await?;
        Ok(())
    }
}
