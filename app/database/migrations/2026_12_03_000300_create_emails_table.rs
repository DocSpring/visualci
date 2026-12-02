use laravel::db::AnyTransaction;

/// The emails outbox (ported as today's), and each person's email choices and sign-up notice.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE emails (
           id BIGSERIAL PRIMARY KEY,
           kind TEXT NOT NULL,
           dedupe_key TEXT NOT NULL UNIQUE,
           organization_id BIGINT REFERENCES organizations(id) ON DELETE CASCADE,
           user_id BIGINT REFERENCES users(id) ON DELETE CASCADE,
           recipient TEXT NOT NULL,
           data JSONB NOT NULL,
           subject TEXT,
           text_body TEXT,
           html_body TEXT,
           state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'sent', 'failed')),
           attempts INTEGER NOT NULL DEFAULT 0,
           last_error TEXT,
           claimed_at TIMESTAMPTZ,
           sent_at TIMESTAMPTZ,
           dismissed_at TIMESTAMPTZ,
           created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
           updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE INDEX emails_pending ON emails (created_at) WHERE state = 'pending';
         CREATE INDEX emails_organization ON emails (organization_id, created_at);
         CREATE INDEX emails_failed ON emails (id) WHERE state = 'failed' AND dismissed_at IS NULL;
         ALTER TABLE users
           ADD COLUMN email_low_credits BOOLEAN NOT NULL DEFAULT true,
           ADD COLUMN email_receipts BOOLEAN NOT NULL DEFAULT true,
           ADD COLUMN signup_notified_at TIMESTAMPTZ;",
    )
    .unprepared()
    .await?;
    Ok(())
}
