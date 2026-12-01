//! `visualci login`: a device-code sign-in for the CLI. The CLI gets a device code (kept secret, stored hashed) and a
//! short user code the person approves in the web app; its next poll then gets a personal access token, once.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000018_device_logins"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE device_logins (
                   id BIGSERIAL PRIMARY KEY,
                   device_code_hash TEXT NOT NULL UNIQUE,
                   user_code TEXT NOT NULL UNIQUE,
                   -- What's asking, shown on the approval page: \"visualci CLI on ada-laptop\".
                   client_name TEXT NOT NULL,
                   user_id BIGINT REFERENCES users(id) ON DELETE CASCADE,
                   approved_at TIMESTAMPTZ,
                   denied_at TIMESTAMPTZ,
                   -- When the CLI collected its token: a device code gives one token, once.
                   consumed_at TIMESTAMPTZ,
                   expires_at TIMESTAMPTZ NOT NULL,
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now()
                 );",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("DROP TABLE device_logins;").await?;
        Ok(())
    }
}
