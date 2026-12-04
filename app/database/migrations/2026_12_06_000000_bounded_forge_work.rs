//! Bounded forge work now that the GitHub App is public (sc-9144, sc-9124).
//!
//! - `access_rechecks`: the people a webhook asked to recheck, waiting for the next `RecheckAccess` run: deliveries
//!   add to it, and one debounced run reads every linked repository's collaborators once for all of them. `/status`
//!   says how long the oldest has waited.
//! - `deferred_webhooks`: verified deliveries for a claimed installation that arrived over its rate limit, kept to be
//!   acted on at the allowed rate (`DrainDeferredWebhooks`) instead of refused, since GitHub never redelivers on its
//!   own. Capped in bytes per installation and in total. `/status` says how long the oldest has waited.
//! - `webhook_redeliveries`: failed deliveries the ten-minute check found in GitHub's delivery log, drained across runs;
//!   `webhook_redelivery_marks` how far it has read the log (and where to go on after a run that stopped at its cap).
//! - `deferred_webhook_bytes`: the bytes kept for later per installation, for free installations and in total.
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

-- Failed deliveries the redelivery check found in the App's delivery log, by GUID, drained across runs: `pending`
-- (to ask GitHub for, from `next_at`), `redelivered` (asked; a newer attempt that fails makes it pending again),
-- `succeeded` (an attempt got a 2xx), `given_up` (after `tries` asks, or older than GitHub keeps), or `skipped` (an
-- unclaimed installation's).
CREATE TABLE webhook_redeliveries (
    guid TEXT PRIMARY KEY,
    installation_id TEXT,
    -- Whether its installation was a paid organization's when it was recorded: paid ones are asked for first.
    paid BOOLEAN NOT NULL DEFAULT false,
    -- The oldest and the newest attempt seen, and the attempt last asked to be redelivered.
    first_attempt_id BIGINT NOT NULL,
    last_attempt_id BIGINT NOT NULL,
    requested_attempt_id BIGINT,
    state TEXT NOT NULL DEFAULT 'pending',
    tries INT NOT NULL DEFAULT 0,
    next_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX webhook_redeliveries_pending ON webhook_redeliveries (paid DESC, first_attempt_id) WHERE state = 'pending';

-- How far the redelivery check has read GitHub's delivery log: everything at or below `delivery_id` is read. A run
-- that stopped at its page cap keeps where to go on (`resume_cursor`) and the newest ID that scan started from
-- (`resume_newest`), which becomes the mark once the scan reaches the old one.
CREATE TABLE webhook_redelivery_marks (
    name TEXT PRIMARY KEY,
    delivery_id BIGINT,
    resume_cursor TEXT,
    resume_newest BIGINT,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Bytes of deliveries kept for later, per installation (`installation:<id>`), for free installations (`free`) and in
-- total (`total`), kept in step with `deferred_webhooks` so keeping one locks only its installation's row.
CREATE TABLE deferred_webhook_bytes (
    scope TEXT PRIMARY KEY,
    bytes BIGINT NOT NULL DEFAULT 0
);

-- Claimed installations' deliveries, by GUID, so one sent twice is acted on once: `processing` from `started_at` (a
-- claim older than two minutes was abandoned, a request cut off or a worker gone, and the next delivery takes it
-- over), then `done`. Kept three days.
CREATE TABLE webhook_deliveries_seen (
    delivery TEXT PRIMARY KEY,
    state TEXT NOT NULL DEFAULT 'processing',
    -- A random token naming the claim: only its holder finishes or lets it go, so a late release can't undo a
    -- takeover's claim.
    owner TEXT NOT NULL DEFAULT '',
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    seen_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX webhook_deliveries_seen_at ON webhook_deliveries_seen (seen_at);

ALTER TABLE user_installations ADD COLUMN repositories_listed INT NOT NULL DEFAULT 0;
ALTER TABLE user_installations ADD COLUMN repositories_total INT;
ALTER TABLE user_installations ADD COLUMN repositories_complete BOOLEAN NOT NULL DEFAULT true;

CREATE INDEX projects_forge_installation ON projects (forge_installation) WHERE forge_installation IS NOT NULL;
"#;
