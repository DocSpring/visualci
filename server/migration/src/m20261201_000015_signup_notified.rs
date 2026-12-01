//! The team hears about each new sign-up once: how the person signed up, and when the email went out. People who
//! signed up before this are marked as told, so nobody gets a burst of old sign-ups.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000015_signup_notified"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE users ADD COLUMN signup_via TEXT, ADD COLUMN signup_notified_at TIMESTAMPTZ; \
                 UPDATE users SET signup_notified_at = now();",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared("ALTER TABLE users DROP COLUMN signup_via, DROP COLUMN signup_notified_at;")
            .await?;
        Ok(())
    }
}
