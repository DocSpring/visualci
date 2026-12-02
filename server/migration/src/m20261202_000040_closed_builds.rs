//! A build waiting for review whose pull request was closed without merging, or whose branch was deleted, stops
//! waiting: its review state is `closed` (`builds::Model::close_waiting`). `branch_checks` records when the forge
//! sync last asked whether a branch with builds waiting still exists, so each is asked at most once a day.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000040_closed_builds"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE builds DROP CONSTRAINT builds_review_state_check, \
                   ADD CONSTRAINT builds_review_state_check CHECK (review_state IN \
                   ('none', 'pending', 'approved', 'rejected', 'auto_approved', 'superseded', 'closed')); \
                 CREATE TABLE branch_checks ( \
                   project_id BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE, \
                   branch TEXT NOT NULL, \
                   checked_at TIMESTAMPTZ NOT NULL DEFAULT now(), \
                   PRIMARY KEY (project_id, branch));",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP TABLE branch_checks; UPDATE builds SET review_state = 'pending' WHERE review_state = 'closed'; \
                 ALTER TABLE builds DROP CONSTRAINT builds_review_state_check, \
                   ADD CONSTRAINT builds_review_state_check CHECK (review_state IN \
                   ('none', 'pending', 'approved', 'rejected', 'auto_approved', 'superseded'));",
            )
            .await?;
        Ok(())
    }
}
