//! A changed snapshot whose every changed region is exactly a change another pull request had approved (merged into
//! this build's history) points at that PR's build: "matches PR #8's approved change". A hint, and what
//! `review only: "matching"` approves; it approves nothing by itself.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000038_matches_approved"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE snapshots ADD COLUMN matches_build_id BIGINT REFERENCES builds(id) ON DELETE SET NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE snapshots DROP COLUMN matches_build_id;").await?;
        Ok(())
    }
}
