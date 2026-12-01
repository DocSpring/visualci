//! Transactional emails (sc-8629): an outbox, so each email is recorded before it's sent and sent once (`dedupe_key`
//! names the event and its period; `data` is what it says, rendered when it's sent), an organization's optional billing
//! email, and each person's notification choices.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000026_emails"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE emails ( \
                   id BIGSERIAL PRIMARY KEY, \
                   kind TEXT NOT NULL, \
                   dedupe_key TEXT NOT NULL UNIQUE, \
                   organization_id BIGINT REFERENCES organizations(id) ON DELETE CASCADE, \
                   user_id BIGINT REFERENCES users(id) ON DELETE CASCADE, \
                   recipient TEXT NOT NULL, \
                   data JSONB NOT NULL, \
                   subject TEXT, \
                   text_body TEXT, \
                   html_body TEXT, \
                   state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'sent', 'failed')), \
                   attempts INTEGER NOT NULL DEFAULT 0, \
                   last_error TEXT, \
                   claimed_at TIMESTAMPTZ, \
                   sent_at TIMESTAMPTZ, \
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(), \
                   updated_at TIMESTAMPTZ NOT NULL DEFAULT now() \
                 ); \
                 CREATE INDEX emails_pending ON emails (created_at) WHERE state = 'pending'; \
                 CREATE INDEX emails_organization ON emails (organization_id, created_at); \
                 ALTER TABLE organizations ADD COLUMN billing_email TEXT; \
                 ALTER TABLE users \
                   ADD COLUMN email_low_credits BOOLEAN NOT NULL DEFAULT true, \
                   ADD COLUMN email_receipts BOOLEAN NOT NULL DEFAULT true;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP TABLE emails; ALTER TABLE organizations DROP COLUMN billing_email; \
                 ALTER TABLE users DROP COLUMN email_low_credits, DROP COLUMN email_receipts;",
            )
            .await?;
        Ok(())
    }
}
