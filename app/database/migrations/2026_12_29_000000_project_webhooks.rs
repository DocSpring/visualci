//! A project's outbound webhook: one URL and a secret (encrypted with `APP_KEY`; it signs each delivery),
//! and the deliveries of its events (`build.waiting`, `build.completed`), each sent once per dedupe key and retried a
//! few times (`jobs::project_webhooks`).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN webhook_url text, ADD COLUMN webhook_secret_enc text;
CREATE TABLE webhook_deliveries (
    id bigserial PRIMARY KEY,
    project_id bigint NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    build_id bigint REFERENCES builds (id) ON DELETE SET NULL,
    event text NOT NULL,
    dedupe_key text NOT NULL UNIQUE,
    payload jsonb NOT NULL,
    state text NOT NULL DEFAULT 'pending',
    attempts integer NOT NULL DEFAULT 0,
    due_at timestamptz NOT NULL DEFAULT now(),
    response_status integer,
    last_error text,
    sent_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX webhook_deliveries_due ON webhook_deliveries (due_at) WHERE state = 'pending';
CREATE INDEX webhook_deliveries_finished ON webhook_deliveries (updated_at) WHERE state <> 'pending';
CREATE INDEX webhook_deliveries_project ON webhook_deliveries (project_id, id DESC);
CREATE INDEX webhook_deliveries_build ON webhook_deliveries (build_id, event, id DESC);
";
