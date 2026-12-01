//! A build's review covers the older pending builds of its suite on its history: those become `superseded`, with a
//! link to the build whose review covered them, so "waiting for review" lists empty on repositories without pull
//! requests.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000016_superseded"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE builds DROP CONSTRAINT builds_review_state_check, \
                   ADD CONSTRAINT builds_review_state_check \
                   CHECK (review_state IN ('none', 'pending', 'approved', 'rejected', 'auto_approved', 'superseded')), \
                   ADD COLUMN superseded_by_build_id BIGINT REFERENCES builds(id) ON DELETE SET NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "UPDATE builds SET review_state = 'pending' WHERE review_state = 'superseded'; \
                 ALTER TABLE builds DROP COLUMN superseded_by_build_id, DROP CONSTRAINT builds_review_state_check, \
                   ADD CONSTRAINT builds_review_state_check \
                   CHECK (review_state IN ('none', 'pending', 'approved', 'rejected', 'auto_approved'));",
            )
            .await?;
        Ok(())
    }
}
