//! Open source projects (sc-8619): what the forge last said about a project's repository (public or not, and whether
//! it's open source), checked once a day; only a project with a public repository can be public here. An open source
//! project draws its credits from a separate monthly pool per organization. Each credit transaction records its
//! project and how much of it came from that pool. `notice` tells the project's members about a change VisualCI made
//! on its own (made private because its repository went private).
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000025_open_source_projects"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE projects \
                   ADD COLUMN repository_public BOOLEAN NOT NULL DEFAULT false, \
                   ADD COLUMN repository_checked_at TIMESTAMPTZ, \
                   ADD COLUMN open_source BOOLEAN NOT NULL DEFAULT false, \
                   ADD COLUMN open_source_note TEXT, \
                   ADD COLUMN open_source_withdrawn BOOLEAN NOT NULL DEFAULT false, \
                   ADD COLUMN notice TEXT; \
                 ALTER TABLE credit_transactions \
                   ADD COLUMN project_id BIGINT REFERENCES projects(id) ON DELETE SET NULL, \
                   ADD COLUMN open_source_credits BIGINT NOT NULL DEFAULT 0; \
                 CREATE INDEX credit_transactions_project ON credit_transactions (project_id, created_at);",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE credit_transactions DROP COLUMN project_id, DROP COLUMN open_source_credits; \
                 ALTER TABLE projects DROP COLUMN repository_public, DROP COLUMN repository_checked_at, \
                   DROP COLUMN open_source, DROP COLUMN open_source_note, DROP COLUMN open_source_withdrawn, \
                   DROP COLUMN notice;",
            )
            .await?;
        Ok(())
    }
}
