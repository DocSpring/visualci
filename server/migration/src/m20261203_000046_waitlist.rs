//! The waitlist (closed sign-ups, 3 Dec 2026): someone who signs in without an account gets no account or organization,
//! only a row here, and Nathan writes to them when VisualCI opens.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261203_000046_waitlist"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE waitlist (
                   id BIGSERIAL PRIMARY KEY,
                   forge TEXT NOT NULL,
                   site TEXT NOT NULL DEFAULT '',
                   forge_user_id TEXT NOT NULL,
                   login TEXT NOT NULL,
                   name TEXT,
                   email TEXT,
                   source TEXT NOT NULL,
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   UNIQUE (forge, site, forge_user_id)
                 );",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("DROP TABLE waitlist;").await?;
        Ok(())
    }
}
