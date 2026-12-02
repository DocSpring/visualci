//! An invitation waits for its invitee to accept it, even when they already have an account. `for_user_id` is that
//! account once VisualCI knows it (an account with that email or login when they're invited, or the person who signs in
//! with that verified email), so the invitation shows on their side.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000035_invitation_for_user"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE invitations ADD COLUMN for_user_id BIGINT REFERENCES users(id) ON DELETE CASCADE;
                 CREATE INDEX invitations_for_user ON invitations (for_user_id) WHERE accepted_at IS NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("ALTER TABLE invitations DROP COLUMN for_user_id;").await?;
        Ok(())
    }
}
