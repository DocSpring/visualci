//! A render's claim carries its own token (`claim_token_hash`, the SHA-256 of what the renderer was given): uploading
//! page images and completing the render need it, so a renderer, or code a malicious PDF ran inside one, can act only
//! on the render it claimed, not on every account's renders with the shared renderer token.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000034_render_job_token"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE renders ADD COLUMN claim_token_hash TEXT;").await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE renders DROP COLUMN claim_token_hash;").await?;
        Ok(())
    }
}
