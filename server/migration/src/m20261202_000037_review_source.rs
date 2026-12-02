//! How each review was made, and why: `source` is `web` (a person in the web app), `oauth` (an MCP client signed in
//! with OAuth: `client_name` is its registered name), `personal_token` or `project_token` (`token_name` is the token's
//! name); `note` is the reviewer's optional note. A baseline points at the review that approved it, so "approved on
//! main" can say by whom and through what.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000037_review_source"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE reviews ADD COLUMN source TEXT NOT NULL DEFAULT 'web', ADD COLUMN token_name TEXT, \
                   ADD COLUMN note TEXT;
                 UPDATE reviews SET source = CASE WHEN client_name IS NOT NULL THEN 'oauth' \
                   WHEN user_id IS NULL THEN 'project_token' WHEN agent IS NOT NULL THEN 'personal_token' ELSE 'web' END;
                 ALTER TABLE baselines ADD COLUMN review_id BIGINT REFERENCES reviews(id) ON DELETE SET NULL;
                 UPDATE baselines bl SET review_id = (SELECT r.id FROM reviews r WHERE r.build_id = bl.build_id \
                   AND r.action = 'approve' AND bl.snapshot_id = ANY(r.snapshot_ids) ORDER BY r.id DESC LIMIT 1) \
                   WHERE bl.approval = 'review';",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE baselines DROP COLUMN review_id; \
                 ALTER TABLE reviews DROP COLUMN source, DROP COLUMN token_name, DROP COLUMN note;",
            )
            .await?;
        Ok(())
    }
}
