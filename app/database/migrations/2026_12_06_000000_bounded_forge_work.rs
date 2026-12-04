//! Bounded forge work now that the GitHub App is public (sc-9144, sc-9124).
//!
//! - `access_rechecks`: the people a webhook asked to recheck, waiting for the next `RecheckAccess` run: deliveries
//!   add to it, and one debounced run reads every linked repository's collaborators once for all of them. `/status`
//!   says how long the oldest has waited.
//! - `deferred_webhooks`: verified deliveries for a claimed installation that arrived over its rate limit, kept to be
//!   acted on at the allowed rate (`DrainDeferredWebhooks`) instead of refused, since GitHub never redelivers on its
//!   own. Capped in bytes per installation and in total. `/status` says how long the oldest has waited.
//! - `webhook_redeliveries`: deliveries GitHub logged as failed that the ten-minute check asked GitHub to redeliver,
//!   by GUID, so each is redelivered once.
//! - `user_installations.repositories_listed`/`repositories_total`/`repositories_complete`: how many of an
//!   installation's repositories the person's last sign-in listed for the picker, of how many GitHub has (`NULL` when
//!   it read none), and whether that's all of them. The picker's search goes to GitHub for an installation it didn't
//!   list completely.
//! - `projects_forge_installation` finds an installation's projects, which every delivery asks (whether anyone has
//!   claimed the installation) and a team change rechecks.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r#"
CREATE TABLE access_rechecks (
    user_id BIGINT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    queued_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE deferred_webhooks (
    id BIGSERIAL PRIMARY KEY,
    installation_id TEXT NOT NULL,
    -- GitHub's delivery GUID (X-GitHub-Delivery), so a redelivered one is kept once.
    delivery TEXT NOT NULL,
    kind TEXT NOT NULL,
    -- The delivery's body, whose signature was checked before it was kept.
    payload TEXT NOT NULL,
    bytes BIGINT NOT NULL,
    attempts INT NOT NULL DEFAULT 0,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX deferred_webhooks_delivery ON deferred_webhooks (delivery) WHERE delivery <> '';
CREATE INDEX deferred_webhooks_installation ON deferred_webhooks (installation_id, id);

CREATE TABLE webhook_redeliveries (
    guid TEXT PRIMARY KEY,
    delivery_id BIGINT NOT NULL,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE user_installations ADD COLUMN repositories_listed INT NOT NULL DEFAULT 0;
ALTER TABLE user_installations ADD COLUMN repositories_total INT;
ALTER TABLE user_installations ADD COLUMN repositories_complete BOOLEAN NOT NULL DEFAULT true;

CREATE INDEX projects_forge_installation ON projects (forge_installation) WHERE forge_installation IS NOT NULL;
"#;
