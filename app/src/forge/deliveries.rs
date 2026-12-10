//! GitHub App deliveries that can't be acted on at once (sc-9144). GitHub never redelivers a delivery on its own, so
//! nothing a claimed installation sends is lost to a limit:
//!
//! - over its rate limit, a verified delivery is kept in `deferred_webhooks` ([`defer`]) and acted on later at the
//!   allowed rate, in the order it came ([`DrainDeferredWebhooks`]: queued when one is kept, and every minute while any
//!   wait); while an installation has deliveries kept, its new ones join them, so none overtakes another. What's kept
//!   is capped in bytes per installation, for free installations together and in total
//!   (`VISUALCI_GITHUB_WEBHOOKS_DEFERRED_*`): past a cap the delivery is answered 503, which GitHub logs as failed, so
//!   the redelivery check sends it again later. `/status` reports `oldest_deferred_webhook_seconds`.
//! - a delivery that never reached the app, or was answered with an error (a deploy, an outage, a cap), is found every
//!   ten minutes in the App's delivery log and redelivered ([`RedeliverFailedWebhooks`]), for claimed installations
//!   only, once each, with `VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_URL` saying each run read the whole log back to the
//!   last one's mark.
//!
//! An unclaimed installation's deliveries over its limit are dropped instead (`webhooks::admit`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use serde_json::{Value, json};

use super::github_app;
use super::webhooks::{self, Claim};
use crate::config::{GithubApp, Limits};

const MB: i64 = 1024 * 1024;

fn megabytes(mb: u64) -> i64 {
    i64::try_from(mb).unwrap_or(i64::MAX / MB).saturating_mul(MB)
}

/// Whether an installation has deliveries kept for later: its new ones join them, so they're acted on in order.
///
/// # Errors
/// On a database error.
pub async fn has_deferred(installation: &str) -> laravel::Result<bool> {
    let id = installation.to_string();
    let found: Option<bool> =
        db::query!("SELECT EXISTS (SELECT 1 FROM deferred_webhooks WHERE installation_id = {id})").scalar().await?;
    Ok(found.unwrap_or(false))
}

/// Keep a claimed installation's verified delivery to act on later. Returns the status to answer (202 kept; past a cap,
/// 503 for a paid installation, which GitHub logs as failed and the redelivery check sends again, or 507 for a free one,
/// which it doesn't) and what happened, for the delivery's log on GitHub.
///
/// The bytes kept are counted in `deferred_webhook_bytes`, in the same transaction: the installation's own row is
/// locked while it's checked and added to, so its cap holds exactly; the `free` and `total` rows are read without a
/// lock and added to in one statement each, so deliveries for different installations never wait on each other, and
/// those two caps may be overshot by the deliveries being kept at that moment (bounded by the bodies in flight: about
/// 100 MB per web process, `webhook_body::IN_FLIGHT_BODY_MB`).
///
/// # Errors
/// On a database or queue error.
pub async fn defer(
    limits: &Limits,
    claim: Claim,
    installation: &str,
    delivery: &str,
    kind: &str,
    body: &[u8],
) -> laravel::Result<(u16, Value)> {
    let payload = String::from_utf8_lossy(body).into_owned();
    let bytes = i64::try_from(payload.len()).unwrap_or(i64::MAX);
    let paid = claim == Claim::Paid;
    let own_cap = megabytes(if paid {
        limits.webhooks_deferred_per_installation_mb
    } else {
        limits.webhooks_deferred_per_free_installation_mb
    });
    let free_cap = megabytes(limits.webhooks_deferred_free_total_mb);
    let total_cap = megabytes(limits.webhooks_deferred_total_mb);
    let (id, delivery_id, kind_s) = (installation.to_string(), delivery.to_string(), kind.to_string());
    let own = format!("installation:{installation}");
    let kept = db::transaction(async |_| {
        db::query!("INSERT INTO deferred_webhook_bytes (scope) VALUES ({own}) ON CONFLICT (scope) DO NOTHING")
            .insert()
            .await?;
        let mine: Option<i64> =
            db::query!("SELECT bytes FROM deferred_webhook_bytes WHERE scope = {own} FOR UPDATE").scalar().await?;
        let shared = db::query!(
            "SELECT COALESCE((SELECT bytes FROM deferred_webhook_bytes WHERE scope = 'free'), 0)::BIGINT AS free, \
               COALESCE((SELECT bytes FROM deferred_webhook_bytes WHERE scope = 'total'), 0)::BIGINT AS all_kept"
        )
        .select_one()
        .await?
        .ok_or_else(|| laravel::Error::msg("no sums"))?;
        let (mine, free, all): (i64, i64, i64) =
            (mine.unwrap_or(0), shared.try_get("free")?, shared.try_get("all_kept")?);
        if mine + bytes > own_cap || all + bytes > total_cap || (!paid && free + bytes > free_cap) {
            return Ok(Err((mine, free, all)));
        }
        let inserted = db::query!(
            "INSERT INTO deferred_webhooks (installation_id, delivery, kind, payload, bytes, paid) \
             VALUES ({id}, {delivery_id}, {kind_s}, {payload}, {bytes}, {paid}) ON CONFLICT DO NOTHING"
        )
        .insert()
        .await?;
        if inserted.rows_affected() > 0 {
            add_bytes(&id, paid, bytes).await?;
        }
        Ok(Ok(()))
    })
    .await?;
    if let Err((mine, free, all)) = kept {
        // A free installation through which a paid organization's projects are linked is redelivered like a paid one
        let redeliver = paid || webhooks::paid_project_linked(installation).await?;
        tracing::error!(
            forge = "github",
            installation,
            delivery,
            kind,
            ?claim,
            kept_for_installation = mine,
            kept_for_free = free,
            kept_in_total = all,
            "a claimed installation's delivery was refused (503, for redelivery): over its rate limit, and the \
             deliveries kept for later are at their cap"
        );
        // A paid installation's: 503, which the redelivery check sends again. A free one's: 507, which it doesn't, so
        // a free installation filling its own share on purpose can't fill the redelivery queue too
        return Ok(if redeliver {
            (
                503,
                json!({ "refused": "over the limit, and the deliveries kept for later are at their cap: GitHub will redeliver it" }),
            )
        } else {
            (
                507,
                json!({ "refused": "over the limit, and this installation's deliveries kept for later are at their cap" }),
            )
        });
    }
    tracing::warn!(forge = "github", installation, delivery, kind, "webhook delivery kept for later");
    DrainDeferredWebhooks.dispatch().await?;
    Ok((202, json!({ "deferred": "kept, and acted on shortly in the order it came" })))
}

/// Add (or, negative, take away) a kept delivery's bytes in the counters: its installation's, `free` for a free one,
/// and `total`.
async fn add_bytes(installation: &str, paid: bool, bytes: i64) -> laravel::Result<()> {
    let own = format!("installation:{installation}");
    for scope in [Some(own), (!paid).then(|| "free".to_string()), Some("total".to_string())].into_iter().flatten() {
        db::query!(
            "INSERT INTO deferred_webhook_bytes (scope, bytes) VALUES ({scope}, GREATEST({bytes}, 0)) \
             ON CONFLICT (scope) DO UPDATE SET bytes = GREATEST(deferred_webhook_bytes.bytes + {bytes}, 0)"
        )
        .insert()
        .await?;
    }
    Ok(())
}

/// Delete a kept delivery and take its bytes out of the counters, in one transaction.
async fn forget(id: i64) -> laravel::Result<()> {
    db::transaction(async |_| {
        let row = db::query!("DELETE FROM deferred_webhooks WHERE id = {id} RETURNING installation_id, paid, bytes")
            .select_one()
            .await?;
        if let Some(r) = row {
            let (installation, paid, bytes): (String, bool, i64) =
                (r.try_get("installation_id")?, r.try_get("paid")?, r.try_get("bytes")?);
            add_bytes(&installation, paid, -bytes).await?;
        }
        Ok(())
    })
    .await
}

/// How many kept deliveries one drain looks at a time, how often one is tried before it's dropped, how long one drain
/// runs at most (well under its lock's ten minutes), and how long a delivery it's acting on is held for it.
const DRAIN_BATCH: i64 = 100;
const MAX_ATTEMPTS: i32 = 5;
pub const DRAIN_RUN_SECONDS: u64 = 240;
/// The most one kept delivery is acted on for, under `webhooks::CLAIM_TAKEOVER_SECONDS`: past it, it's a failure that
/// lets its claim go.
pub const PROCESS_SECONDS: u64 = 90;
const CLAIM_SECONDS: i64 = 300;

/// What a drain did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Drained {
    pub processed: usize,
    pub failed: usize,
    /// Installations left for a later run: still over their limit, or another run is acting on one of theirs.
    pub blocked: usize,
}

/// Act on kept deliveries, oldest first, each counted against its installation's limit (by its claim now) as a new
/// delivery is. An installation still over its limit, or with a delivery another run holds, is left out (in SQL, so its
/// payloads aren't read) until the next run, so its deliveries stay in order. Each delivery is held for this run
/// (`claimed_until`) while it's acted on, so two runs never act on the same one; a run stops after
/// [`DRAIN_RUN_SECONDS`]. Each hold counts as an attempt (so one that kills the worker counts too); a delivery is
/// dropped with an error after [`MAX_ATTEMPTS`].
///
/// # Errors
/// On a database error.
pub async fn drain(app: &GithubApp, limits: &Limits) -> laravel::Result<Drained> {
    let started = Instant::now();
    let mut drained = Drained::default();
    let mut blocked: Vec<String> = Vec::new();
    let mut claims: HashMap<String, Claim> = HashMap::new();
    let mut after = 0i64;
    'runs: while started.elapsed() < Duration::from_secs(DRAIN_RUN_SECONDS) {
        let left_out = Value::Array(blocked.iter().map(|b| Value::String(b.clone())).collect()).to_string();
        let rows = db::query!(
            "SELECT id, installation_id, kind, (claimed_until IS NOT NULL AND claimed_until > now()) AS held \
             FROM deferred_webhooks WHERE id > {after} \
               AND NOT (installation_id = ANY (SELECT jsonb_array_elements_text({left_out}::jsonb))) \
             ORDER BY id LIMIT {DRAIN_BATCH}"
        )
        .select()
        .await?;
        if rows.is_empty() {
            break;
        }
        for r in &rows {
            let (id, installation, kind): (i64, String, String) =
                (r.try_get("id")?, r.try_get("installation_id")?, r.try_get("kind")?);
            after = id;
            if blocked.contains(&installation) {
                continue;
            }
            if started.elapsed() >= Duration::from_secs(DRAIN_RUN_SECONDS) {
                break 'runs;
            }
            let claim = match claims.get(&installation) {
                Some(c) => *c,
                None => {
                    let c = if installation.is_empty() { Claim::Free } else { webhooks::claim(&installation).await? };
                    claims.insert(installation.clone(), c);
                    c
                }
            };
            let scope = (!installation.is_empty()).then_some(installation.as_str());
            if r.try_get::<bool>("held")?
                || webhooks::admit(limits, &kind, scope, claim).await == webhooks::Admission::Over
            {
                blocked.push(installation);
                drained.blocked += 1;
                continue;
            }
            // Held for this run, and counted as an attempt now, so one that kills the worker is still counted; another
            // run that got here first holds it, and its installation waits
            let Some(held) = db::query!(
                "UPDATE deferred_webhooks SET claimed_until = now() + {CLAIM_SECONDS} * interval '1 second', \
                   attempts = attempts + 1 \
                 WHERE id = {id} AND (claimed_until IS NULL OR claimed_until < now()) \
                 RETURNING delivery, payload, attempts"
            )
            .select_one()
            .await?
            else {
                blocked.push(installation);
                drained.blocked += 1;
                continue;
            };
            let (delivery, payload, attempts): (String, String, i32) =
                (held.try_get("delivery")?, held.try_get("payload")?, held.try_get("attempts")?);
            if attempts > MAX_ATTEMPTS {
                forget(id).await?;
                tracing::error!(
                    forge = "github",
                    kind,
                    delivery,
                    attempts,
                    "kept webhook delivery dropped: tried too often"
                );
                drained.failed += 1;
                continue;
            }
            // Claimed before it's acted on: one acted on already (GitHub sent it twice) is let go; one another request
            // is acting on right now waits, with its installation, for the next run
            let delivery_claim = if claim.claimed() {
                webhooks::claim_delivery(&delivery).await?
            } else {
                webhooks::DeliveryClaim::Claimed(String::new())
            };
            if delivery_claim == webhooks::DeliveryClaim::InProgress {
                db::query!(
                    "UPDATE deferred_webhooks SET claimed_until = NULL, attempts = attempts - 1 WHERE id = {id}"
                )
                .update()
                .await?;
                blocked.push(installation);
                drained.blocked += 1;
                continue;
            }
            let owner = match &delivery_claim {
                webhooks::DeliveryClaim::Claimed(owner) => Some(owner.clone()),
                _ => None,
            };
            let outcome = if owner.is_some() {
                match serde_json::from_str::<Value>(&payload) {
                    // Under the claim's takeover time, so a live copy can't take it over while it's still running
                    Ok(event) => match tokio::time::timeout(
                        Duration::from_secs(PROCESS_SECONDS),
                        webhooks::process(app, &kind, &event, claim.claimed()),
                    )
                    .await
                    {
                        Ok(outcome) => outcome,
                        Err(_) => Err(laravel::Error::msg(format!("acting on it took over {PROCESS_SECONDS} seconds"))),
                    },
                    Err(e) => Err(laravel::abort_with(400, e.to_string())),
                }
            } else {
                Ok(json!({ "duplicate": "acted on already" }))
            };
            match outcome {
                Ok(outcome) => {
                    if let (true, Some(owner)) = (claim.claimed(), &owner) {
                        webhooks::finish_delivery(&delivery, owner).await?;
                    }
                    forget(id).await?;
                    tracing::info!(forge = "github", kind, delivery, outcome = %outcome, "kept webhook delivery acted on");
                    drained.processed += 1;
                }
                Err(e) => {
                    if let (true, Some(owner)) = (claim.claimed(), &owner) {
                        webhooks::release_delivery(&delivery, owner).await?;
                    }
                    if attempts >= MAX_ATTEMPTS || e.status().is_client_error() {
                        forget(id).await?;
                        tracing::error!(forge = "github", kind, delivery, error = %e, "kept webhook delivery dropped: it failed");
                    } else {
                        db::query!("UPDATE deferred_webhooks SET claimed_until = NULL WHERE id = {id}")
                            .update()
                            .await?;
                        tracing::warn!(forge = "github", kind, delivery, error = %e, "kept webhook delivery failed: trying again later");
                        // Its installation's later deliveries wait for it, in order
                        blocked.push(installation);
                    }
                    drained.failed += 1;
                }
            }
        }
    }
    Ok(drained)
}

/// Act on the deliveries kept over the limit ([`drain`]). Queued when one is kept (debounced: a burst makes one run),
/// and every minute; one run at a time (a lock longer than [`DRAIN_RUN_SECONDS`]).
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DrainDeferredWebhooks;

#[job(debounce_for = 5.seconds(), max_wait = 30.seconds())]
impl DrainDeferredWebhooks {
    async fn handle(
        self,
        app: laravel::config::Section<GithubApp>,
        limits: laravel::config::Section<Limits>,
    ) -> laravel::Result<()> {
        use laravel::time::ToSpan;
        let ran = laravel::cache::lock("webhooks:drain", 10.minutes())?
            .get(|| super::calls::in_job("DrainDeferredWebhooks", drain(&app, &limits)))
            .await?;
        if let Some(d) = ran
            && d != Drained::default()
        {
            tracing::info!(processed = d.processed, failed = d.failed, blocked = d.blocked, "kept webhook deliveries");
        }
        Ok(())
    }
}

/// How far back the redelivery check reads on its first run, how many pages of the delivery log (100 each) one run reads
/// at most, how many deliveries it asks for in one run and for one installation, how often one is asked for before it's
/// given up, and how long GitHub keeps a delivery to redeliver.
pub const REDELIVERY_WINDOW_HOURS: i64 = 24;
pub const REDELIVERY_PAGES: usize = 100;
pub const REDELIVERIES_PER_RUN: usize = 50;
pub const REDELIVERIES_PER_INSTALLATION: usize = 10;
pub const REDELIVERY_TRIES: i32 = 5;
pub const PENDING_PER_FREE_INSTALLATION: i64 = 100;
const REDELIVERY_KEPT_HOURS: i64 = 72;

/// What a redelivery run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Redelivered {
    /// Entries of the delivery log read.
    pub read: usize,
    pub redelivered: usize,
    /// Asks GitHub refused (tried again later, with a backoff).
    pub refused: usize,
    /// Deliveries given up this run (asked for too often, or older than GitHub keeps).
    pub given_up: usize,
    /// Failed deliveries of unclaimed installations, left alone.
    pub skipped: usize,
    /// Failed deliveries still waiting to be asked for after this run (past its share, or backing off).
    pub waiting: usize,
    /// The log wasn't read back to the last run's mark within the page cap: the next run goes on from where this one
    /// stopped.
    pub partial: bool,
}

/// A redelivery run's heartbeat: a failure when it stopped at its page cap before reading the log back to the last
/// run's mark (the next run goes on from there, but the log is filling faster than it's read).
///
/// # Errors
/// That.
pub fn health(r: &Redelivered) -> Result<(), String> {
    if r.partial {
        return Err(format!(
            "the delivery log wasn't read back to the last run's mark within {REDELIVERY_PAGES} pages: the next run goes \
             on from where this one stopped"
        ));
    }
    Ok(())
}

/// Record a page of the delivery log: each failed attempt makes its delivery pending (or, after it was redelivered, a
/// newer failed attempt makes it pending again, with a backoff), and an attempt that got a 2xx marks it succeeded.
///
/// Only claimed installations' deliveries are recorded (paid ones, and those a paid organization's projects are linked
/// through, marked `paid`: asked for first, and not held to a free installation's queue cap), and not a free
/// installation's 507 (its own store at its cap, `defer`).
///
/// The log is read newest first, so `succeeded` carries the GUIDs that got a 2xx on this scan's earlier pages: an older
/// failed attempt of one of them isn't recorded. (One whose success was read on an earlier run may be recorded and
/// redelivered; the webhook acts on a claimed installation's delivery once, by its GUID.)
async fn record_page(
    items: &[Value],
    succeeded: &mut HashSet<String>,
    claims: &mut HashMap<String, (Claim, bool)>,
) -> laravel::Result<()> {
    let mut failed = Vec::new();
    let mut ok = Vec::new();
    for item in items {
        if let (Some(guid), true) =
            (item["guid"].as_str(), item["status_code"].as_i64().is_some_and(|c| (200..300).contains(&c)))
        {
            succeeded.insert(guid.to_string());
        }
    }
    for item in items {
        let (Some(guid), Some(id)) = (item["guid"].as_str(), item["id"].as_i64()) else { continue };
        let installation = item["installation_id"].as_i64().map(|i| i.to_string());
        if succeeded.contains(guid) {
            ok.push(json!({ "guid": guid, "id": id, "installation": installation, "paid": false }));
            continue;
        }
        // A free installation's own store at its cap (507): not sent again
        let Some(installation) = installation else { continue };
        if item["status_code"].as_i64() == Some(507) {
            continue;
        }
        let (claim, first) = match claims.get(&installation) {
            Some(c) => *c,
            None => {
                let c = webhooks::claim(&installation).await?;
                // Asked for first, and not held to a free installation's queue cap: a paid installation's, or one a
                // paid organization's projects are linked through
                let first = c == Claim::Paid || webhooks::paid_project_linked(&installation).await?;
                claims.insert(installation.clone(), (c, first));
                (c, first)
            }
        };
        if claim.claimed() {
            failed.push(json!({ "guid": guid, "id": id, "installation": installation, "paid": first }));
        }
    }
    let (failed, ok) = (Value::Array(failed).to_string(), Value::Array(ok).to_string());
    db::query!(
        "INSERT INTO webhook_redeliveries (guid, installation_id, paid, first_attempt_id, last_attempt_id) \
         SELECT DISTINCT ON (guid) guid, installation, paid, id, id \
           FROM jsonb_to_recordset({failed}::jsonb) AS x(guid text, id bigint, installation text, paid boolean) \
           ORDER BY guid, id DESC \
         ON CONFLICT (guid) DO UPDATE SET \
           first_attempt_id = LEAST(webhook_redeliveries.first_attempt_id, EXCLUDED.first_attempt_id), \
           last_attempt_id = GREATEST(webhook_redeliveries.last_attempt_id, EXCLUDED.last_attempt_id), \
           state = CASE WHEN webhook_redeliveries.state = 'redelivered' \
               AND EXCLUDED.last_attempt_id > COALESCE(webhook_redeliveries.requested_attempt_id, 0) \
             THEN 'pending' ELSE webhook_redeliveries.state END, \
           next_at = CASE WHEN webhook_redeliveries.state = 'redelivered' \
               AND EXCLUDED.last_attempt_id > COALESCE(webhook_redeliveries.requested_attempt_id, 0) \
             THEN now() + interval '10 minutes' * power(2, LEAST(webhook_redeliveries.tries, 8)) \
             ELSE webhook_redeliveries.next_at END, \
           updated_at = now()"
    )
    .insert()
    .await?;
    db::query!(
        "UPDATE webhook_redeliveries r SET state = 'succeeded', updated_at = now() \
         FROM jsonb_to_recordset({ok}::jsonb) AS x(guid text, id bigint, installation text, paid boolean) \
         WHERE r.guid = x.guid AND r.state IN ('pending', 'redelivered')"
    )
    .update()
    .await?;
    // At most PENDING_PER_FREE_INSTALLATION waiting for one free installation: the rest are given up at once, so free
    // installations (which anyone can make) can't keep a queue ahead of anyone
    let given_up = db::query!(
        "UPDATE webhook_redeliveries SET state = 'given_up', \
           error = 'more failed deliveries waiting than a free installation may have', updated_at = now() \
         WHERE guid IN (SELECT guid FROM (SELECT guid, row_number() OVER (PARTITION BY installation_id \
             ORDER BY first_attempt_id DESC) AS n FROM webhook_redeliveries WHERE state = 'pending' AND NOT paid) x \
           WHERE n > {PENDING_PER_FREE_INSTALLATION})"
    )
    .update()
    .await?;
    if given_up > 0 {
        tracing::error!(
            forge = "github",
            given_up,
            "failed webhook deliveries of free installations given up: more waiting than one may have"
        );
    }
    Ok(())
}

/// Read the App's delivery log, newest first, back to the last run's mark (on a first run, [`REDELIVERY_WINDOW_HOURS`]
/// back), at most `max_pages` pages, recording every failed delivery ([`record_page`]). A run that stops at the cap
/// keeps where to go on and goes on from there next time; the mark moves only once a scan has read everything back to
/// the old one. Returns entries read and whether it stopped at the cap.
async fn read_log(app: &GithubApp, max_pages: usize) -> laravel::Result<(usize, bool)> {
    let state = db::query!(
        "SELECT delivery_id, resume_cursor, resume_newest FROM webhook_redelivery_marks WHERE name = 'github'"
    )
    .select_one()
    .await?;
    let (mark, mut cursor, mut newest): (Option<i64>, Option<String>, Option<i64>) = match &state {
        Some(r) => (r.try_get("delivery_id")?, r.try_get("resume_cursor")?, r.try_get("resume_newest")?),
        None => (None, None, None),
    };
    let since = laravel::now().timestamp().as_second() - REDELIVERY_WINDOW_HOURS * 3600;
    let mut read = 0;
    let mut pages = 0;
    let mut reached = false;
    let mut succeeded = HashSet::new();
    let mut claims = HashMap::new();
    while pages < max_pages {
        let (items, next) = match github_app::hook_deliveries(app, cursor.as_deref()).await {
            Ok(page) => page,
            // A saved cursor GitHub no longer takes (expired): start again from the newest, back to the mark
            Err(e) if cursor.is_some() && e.to_string().contains("HTTP 4") => {
                tracing::warn!(error = %e, "GitHub refused the delivery log's saved cursor: reading again from the newest");
                (cursor, newest) = (None, None);
                pages += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        pages += 1;
        let mut page = Vec::new();
        for item in items {
            let Some(id) = item["id"].as_i64() else { continue };
            let delivered = item["delivered_at"]
                .as_str()
                .and_then(|t| t.parse::<laravel::time::Timestamp>().ok())
                .map_or(0, |t| t.as_second());
            if mark.is_some_and(|m| id <= m) || (mark.is_none() && delivered < since) {
                reached = true;
                break;
            }
            newest = Some(newest.map_or(id, |n| n.max(id)));
            page.push(item);
        }
        read += page.len();
        record_page(&page, &mut succeeded, &mut claims).await?;
        if reached {
            break;
        }
        match next {
            Some(c) => cursor = Some(c),
            None => {
                reached = true;
                break;
            }
        }
    }
    if reached {
        let mark = newest.or(mark);
        db::query!(
            "INSERT INTO webhook_redelivery_marks (name, delivery_id) VALUES ('github', {mark}) \
             ON CONFLICT (name) DO UPDATE SET delivery_id = EXCLUDED.delivery_id, resume_cursor = NULL, \
               resume_newest = NULL, updated_at = now()"
        )
        .insert()
        .await?;
    } else {
        db::query!(
            "INSERT INTO webhook_redelivery_marks (name, delivery_id, resume_cursor, resume_newest) \
             VALUES ('github', {mark}, {cursor}, {newest}) \
             ON CONFLICT (name) DO UPDATE SET resume_cursor = EXCLUDED.resume_cursor, \
               resume_newest = EXCLUDED.resume_newest, updated_at = now()"
        )
        .insert()
        .await?;
    }
    Ok((read, !reached))
}

/// The redelivery check: read the delivery log ([`read_log`]), then ask GitHub to redeliver pending failed deliveries
/// of claimed installations: paid installations first, then oldest first, at most [`REDELIVERIES_PER_INSTALLATION`]
/// for one installation and [`REDELIVERIES_PER_RUN`] in all; the rest wait for later runs. A delivery whose
/// redelivery fails again is asked for again with a backoff (10 minutes, doubling), and given up with an error after
/// [`REDELIVERY_TRIES`] asks, or once GitHub no longer keeps it. An ask GitHub refuses is recorded with its error, and
/// the run goes on.
///
/// # Errors
/// When GitHub's log can't be read, or on a database error.
pub async fn redeliver_failed(app: &GithubApp, max_pages: usize) -> laravel::Result<Redelivered> {
    let mut done = Redelivered::default();
    let (read, partial) = read_log(app, max_pages).await?;
    (done.read, done.partial) = (read, partial);

    let too_old = db::query!(
        "UPDATE webhook_redeliveries SET state = 'given_up', error = COALESCE(error, 'older than GitHub keeps'), \
           updated_at = now() \
         WHERE state IN ('pending', 'redelivered') AND created_at < now() - {REDELIVERY_KEPT_HOURS} * interval '1 hour' \
         RETURNING guid"
    )
    .select()
    .await?;
    for r in &too_old {
        tracing::error!(
            forge = "github",
            guid = r.try_get::<String>("guid")?,
            "a failed webhook delivery was given up: older than GitHub keeps"
        );
    }
    done.given_up += too_old.len();

    let rows = db::query!(
        "SELECT guid, installation_id, last_attempt_id, tries FROM webhook_redeliveries \
         WHERE state = 'pending' AND next_at <= now() ORDER BY paid DESC, first_attempt_id LIMIT 2000"
    )
    .select()
    .await?;
    let mut claims: HashMap<String, Claim> = HashMap::new();
    // Paid installations first (best claim first), each one's oldest first
    type ByInstallation = BTreeMap<(std::cmp::Reverse<Claim>, String), Vec<(String, i64, i32)>>;
    let mut by_installation: ByInstallation = BTreeMap::new();
    for r in &rows {
        let (guid, installation, attempt, tries): (String, Option<String>, i64, i32) =
            (r.try_get("guid")?, r.try_get("installation_id")?, r.try_get("last_attempt_id")?, r.try_get("tries")?);
        let installation = installation.unwrap_or_default();
        let claim = match claims.get(&installation) {
            Some(c) => *c,
            None => {
                let c = if installation.is_empty() { Claim::Unclaimed } else { webhooks::claim(&installation).await? };
                claims.insert(installation.clone(), c);
                c
            }
        };
        if !claim.claimed() {
            db::query!("UPDATE webhook_redeliveries SET state = 'skipped', updated_at = now() WHERE guid = {guid}")
                .update()
                .await?;
            done.skipped += 1;
            continue;
        }
        by_installation.entry((std::cmp::Reverse(claim), installation)).or_default().push((guid, attempt, tries));
    }
    let mut chosen = Vec::new();
    for list in by_installation.values_mut() {
        let room = REDELIVERIES_PER_RUN.saturating_sub(chosen.len());
        let take = list.len().min(REDELIVERIES_PER_INSTALLATION).min(room);
        done.waiting += list.len() - take;
        chosen.extend(list.drain(..take));
    }
    for (guid, attempt, tries) in chosen {
        let tries = tries + 1;
        match github_app::redeliver(app, attempt).await {
            Ok(()) => {
                db::query!(
                    "UPDATE webhook_redeliveries SET state = 'redelivered', tries = {tries}, \
                       requested_attempt_id = {attempt}, error = NULL, updated_at = now() WHERE guid = {guid}"
                )
                .update()
                .await?;
                done.redelivered += 1;
                tracing::info!(
                    forge = "github",
                    guid,
                    delivery_id = attempt,
                    tries,
                    "failed webhook delivery redelivered"
                );
            }
            Err(e) => {
                let error = e.to_string();
                let state = if tries >= REDELIVERY_TRIES { "given_up" } else { "pending" };
                db::query!(
                    "UPDATE webhook_redeliveries SET state = {state}, tries = {tries}, error = {error}, \
                       next_at = now() + interval '10 minutes' * power(2, LEAST({tries}, 8)), updated_at = now() \
                     WHERE guid = {guid}"
                )
                .update()
                .await?;
                done.refused += 1;
                if state == "given_up" {
                    done.given_up += 1;
                    tracing::error!(
                        forge = "github",
                        guid,
                        delivery_id = attempt,
                        error,
                        "a failed webhook delivery was given up"
                    );
                } else {
                    tracing::warn!(
                        forge = "github",
                        guid,
                        delivery_id = attempt,
                        error,
                        "redelivering a failed webhook delivery was refused"
                    );
                }
            }
        }
    }
    // Redelivered and failed again, asked for too often
    let exhausted = db::query!(
        "UPDATE webhook_redeliveries SET state = 'given_up', \
           error = COALESCE(error, 'redelivered and failed again too often'), updated_at = now() \
         WHERE state = 'pending' AND tries >= {REDELIVERY_TRIES} RETURNING guid"
    )
    .select()
    .await?;
    for r in &exhausted {
        tracing::error!(
            forge = "github",
            guid = r.try_get::<String>("guid")?,
            "a failed webhook delivery was given up: redelivered and failed again too often"
        );
    }
    done.given_up += exhausted.len();
    db::query!("DELETE FROM webhook_redeliveries WHERE updated_at < now() - interval '7 days'").delete().await?;
    db::query!("DELETE FROM webhook_deliveries_seen WHERE seen_at < now() - interval '3 days'").delete().await?;
    Ok(done)
}

/// Every ten minutes: [`redeliver_failed`], with its heartbeat ([`health`]).
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RedeliverFailedWebhooks;

#[job]
impl RedeliverFailedWebhooks {
    async fn handle(self, app: laravel::config::Section<GithubApp>) -> laravel::Result<()> {
        use crate::heartbeat::{Heartbeat, push, push_after};
        if !github_app::configured(&app) {
            // GitLab's deliveries are claimed in the same table, with or without the GitHub App
            db::query!("DELETE FROM webhook_deliveries_seen WHERE seen_at < now() - interval '3 days'")
                .delete()
                .await?;
            let health = Err("the GitHub App isn't configured, so failed deliveries aren't redelivered".into());
            push(Heartbeat::WebhookRedelivery, health).await;
            return Ok(());
        }
        let result = super::calls::in_job("RedeliverFailedWebhooks", redeliver_failed(&app, REDELIVERY_PAGES)).await;
        let health = match &result {
            Ok(r) => {
                tracing::info!(
                    read = r.read,
                    redelivered = r.redelivered,
                    refused = r.refused,
                    given_up = r.given_up,
                    skipped = r.skipped,
                    waiting = r.waiting,
                    partial = r.partial,
                    "webhook redelivery check"
                );
                health(r)
            }
            Err(e) => Err(e.to_string()),
        };
        // Every ten minutes, with Gatus's heartbeat interval 25: one failed run is left to the next, two in a row alert
        // (a third skipped push would pass the interval anyway), and so does no run at all
        push_after(Heartbeat::WebhookRedelivery, health, 2).await;
        result.map(|_| ())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(DrainDeferredWebhooks).every_minute().without_overlapping().blocking();
    schedule.job(RedeliverFailedWebhooks).every_ten_minutes().without_overlapping().blocking();
}
