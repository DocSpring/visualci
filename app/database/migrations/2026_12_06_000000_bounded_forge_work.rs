//! Bounded forge work now that the GitHub App is public (sc-9144, sc-9124).
//!
//! - `access_rechecks`: the people a webhook asked to recheck, waiting for the next `RecheckAccess` run: deliveries
//!   add to it, and one debounced run reads every linked repository's collaborators once for all of them. `/status`
//!   says how long the oldest has waited.
//! - `deferred_webhooks`: verified deliveries for a claimed installation that arrived over its rate limit, kept to be
//!   acted on at the allowed rate (`DrainDeferredWebhooks`) instead of refused, since GitHub never redelivers on its
//!   own. Capped in bytes per installation and in total. `/status` says how long the oldest has waited.
//! - `webhook_redeliveries`: deliveries GitHub logged as failed that the ten-minute check asked GitHub to redeliver,
//!   by GUID, so each is redelivered once (a refused request is asked again, up to 3 times);
//!   `webhook_redelivery_marks` the newest delivery it has read, so the next run reads back to there.
//! - `webhook_deliveries_seen`: claimed installations' deliveries acted on, by GUID, so one GitHub sends twice is acted
//!   on once.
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
    -- Whether its installation was a paid organization's when it was kept (free ones share a smaller cap).
    paid BOOLEAN NOT NULL DEFAULT false,
    attempts INT NOT NULL DEFAULT 0,
    -- A drain acting on it until then: another run leaves it (and the rest of its installation's) alone.
    claimed_until TIMESTAMPTZ,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX deferred_webhooks_delivery ON deferred_webhooks (delivery) WHERE delivery <> '';
CREATE INDEX deferred_webhooks_installation ON deferred_webhooks (installation_id, id);

CREATE TABLE webhook_redeliveries (
    guid TEXT PRIMARY KEY,
    delivery_id BIGINT NOT NULL,
    -- How many times it was asked for, and the last error when GitHub refused (it's asked again, up to 3 times).
    attempts INT NOT NULL DEFAULT 1,
    error TEXT,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The newest delivery ID the redelivery check has read: the next run reads back to it.
CREATE TABLE webhook_redelivery_marks (
    name TEXT PRIMARY KEY,
    delivery_id BIGINT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Claimed installations' deliveries acted on, by GUID, so one sent twice is acted on once. Kept three days.
CREATE TABLE webhook_deliveries_seen (
    delivery TEXT PRIMARY KEY,
    seen_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX webhook_deliveries_seen_at ON webhook_deliveries_seen (seen_at);

ALTER TABLE user_installations ADD COLUMN repositories_listed INT NOT NULL DEFAULT 0;
ALTER TABLE user_installations ADD COLUMN repositories_total INT;
ALTER TABLE user_installations ADD COLUMN repositories_complete BOOLEAN NOT NULL DEFAULT true;

CREATE INDEX projects_forge_installation ON projects (forge_installation) WHERE forge_installation IS NOT NULL;
"#;
