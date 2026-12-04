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

use std::collections::{BTreeMap, HashMap};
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

/// Keep a claimed installation's verified delivery to act on later. Returns the status to answer (202 kept, 503 past a
/// cap, so GitHub logs it as failed and the redelivery check sends it again) and what happened, for the delivery's log
/// on GitHub. The caps are checked and the delivery kept under one lock, so concurrent deliveries can't overshoot them.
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
    let kept = db::transaction(async |_| {
        db::query!("SELECT pg_advisory_xact_lock(hashtext('deferred_webhooks'))").statement().await?;
        let row = db::query!(
            "SELECT COALESCE((SELECT SUM(bytes) FROM deferred_webhooks WHERE installation_id = {id}), 0)::BIGINT AS mine, \
               COALESCE((SELECT SUM(bytes) FROM deferred_webhooks WHERE NOT paid), 0)::BIGINT AS free, \
               COALESCE((SELECT SUM(bytes) FROM deferred_webhooks), 0)::BIGINT AS all_kept"
        )
        .select_one()
        .await?
        .ok_or_else(|| laravel::Error::msg("no sums"))?;
        let (mine, free, all): (i64, i64, i64) = (row.try_get("mine")?, row.try_get("free")?, row.try_get("all_kept")?);
        if mine + bytes > own_cap || all + bytes > total_cap || (!paid && free + bytes > free_cap) {
            return Ok(Err((mine, free, all)));
        }
        db::query!(
            "INSERT INTO deferred_webhooks (installation_id, delivery, kind, payload, bytes, paid) \
             VALUES ({id}, {delivery_id}, {kind_s}, {payload}, {bytes}, {paid}) ON CONFLICT DO NOTHING"
        )
        .insert()
        .await?;
        Ok(Ok(()))
    })
    .await?;
    if let Err((mine, free, all)) = kept {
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
        return Ok((
            503,
            json!({ "refused": "over the limit, and the deliveries kept for later are at their cap: GitHub will redeliver it" }),
        ));
    }
    tracing::warn!(forge = "github", installation, delivery, kind, "webhook delivery kept for later");
    DrainDeferredWebhooks.dispatch().await?;
    Ok((202, json!({ "deferred": "kept, and acted on shortly in the order it came" })))
}

/// How many kept deliveries one drain looks at a time, how often one is tried before it's dropped, how long one drain
/// runs at most (well under its lock's ten minutes), and how long a delivery it's acting on is held for it.
const DRAIN_BATCH: i64 = 100;
const MAX_ATTEMPTS: i32 = 5;
pub const DRAIN_RUN_SECONDS: u64 = 240;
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
/// [`DRAIN_RUN_SECONDS`]. A delivery that fails is tried again on later runs, then dropped with an error after
/// [`MAX_ATTEMPTS`].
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
            // Held for this run; another run that got here first holds it, and its installation waits
            let Some(held) = db::query!(
                "UPDATE deferred_webhooks SET claimed_until = now() + {CLAIM_SECONDS} * interval '1 second' \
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
            let outcome = if claim.claimed() && webhooks::seen(&delivery).await? {
                Ok(json!({ "duplicate": "acted on already" }))
            } else {
                match serde_json::from_str::<Value>(&payload) {
                    Ok(event) => webhooks::process(app, &kind, &event, claim.claimed()).await,
                    Err(e) => Err(laravel::abort_with(400, e.to_string())),
                }
            };
            match outcome {
                Ok(outcome) => {
                    if claim.claimed() {
                        webhooks::mark_seen(&delivery).await?;
                    }
                    db::query!("DELETE FROM deferred_webhooks WHERE id = {id}").delete().await?;
                    tracing::info!(forge = "github", kind, delivery, outcome = %outcome, "kept webhook delivery acted on");
                    drained.processed += 1;
                }
                Err(e) if attempts + 1 >= MAX_ATTEMPTS || e.status().is_client_error() => {
                    db::query!("DELETE FROM deferred_webhooks WHERE id = {id}").delete().await?;
                    tracing::error!(forge = "github", kind, delivery, error = %e, "kept webhook delivery dropped: it failed");
                    drained.failed += 1;
                }
                Err(e) => {
                    db::query!(
                        "UPDATE deferred_webhooks SET attempts = attempts + 1, claimed_until = NULL WHERE id = {id}"
                    )
                    .update()
                    .await?;
                    tracing::warn!(forge = "github", kind, delivery, error = %e, "kept webhook delivery failed: trying again later");
                    drained.failed += 1;
                    // Its installation's later deliveries wait for it, in order
                    blocked.push(installation);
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

/// How far back the redelivery check looks at most, how many pages of the delivery log (100 each) it reads at most to
/// get back to the last run's mark, how many deliveries it redelivers in one run, how many of them one installation
/// gets, and how often a refused redelivery is asked for.
pub const REDELIVERY_WINDOW_HOURS: i64 = 24;
pub const REDELIVERY_PAGES: usize = 100;
pub const REDELIVERIES_PER_RUN: usize = 50;
pub const REDELIVERIES_PER_INSTALLATION: usize = 10;
const REDELIVERY_TRIES: i32 = 3;

/// What a redelivery run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Redelivered {
    pub read: usize,
    pub redelivered: usize,
    /// Redeliveries GitHub refused (recorded, and asked for again next run up to 3 times).
    pub refused: usize,
    /// Failed deliveries left alone: an unclaimed installation's, or one already redelivered.
    pub skipped: usize,
    /// Failed deliveries left for the next run: past this run's share.
    pub left: usize,
    /// The log wasn't read back to the last run's mark (or the window's start): more than its page cap.
    pub partial: bool,
}

/// A redelivery run's heartbeat: a failure when it didn't read the whole log back to the last run's mark, since
/// deliveries it didn't read may never be redelivered.
///
/// # Errors
/// That.
pub fn health(r: &Redelivered) -> Result<(), String> {
    if r.partial {
        return Err(format!(
            "the delivery log wasn't read back to the last run's mark within {REDELIVERY_PAGES} pages: failed deliveries \
             past them aren't redelivered"
        ));
    }
    Ok(())
}

/// A failed delivery to redeliver.
#[derive(Clone)]
struct Failed {
    guid: String,
    /// The newest attempt's ID, which a redelivery names.
    id: i64,
    installation: String,
}

/// Read the App's delivery log back to the last run's mark (the newest delivery ID it read, at most
/// [`REDELIVERY_WINDOW_HOURS`] back and `max_pages` pages), and ask GitHub to redeliver each delivery that never got a
/// 2xx in any attempt for a claimed installation: paid installations first, then oldest first, at most
/// [`REDELIVERIES_PER_INSTALLATION`] for one installation and [`REDELIVERIES_PER_RUN`] in all, once per delivery
/// (`webhook_redeliveries`). A redelivery GitHub refuses is recorded with its error and the run goes on; later runs ask
/// for it again first, up to 3 times in all.
///
/// # Errors
/// When GitHub's log can't be read, or on a database error.
pub async fn redeliver_failed(app: &GithubApp, max_pages: usize) -> laravel::Result<Redelivered> {
    let since = laravel::now().timestamp().as_second() - REDELIVERY_WINDOW_HOURS * 3600;
    let mark: Option<i64> =
        db::query!("SELECT delivery_id FROM webhook_redelivery_marks WHERE name = 'github'").scalar().await?;
    let mut done = Redelivered::default();
    // GUID -> (succeeded in some attempt, newest attempt's ID, oldest attempt's ID, installation)
    let mut seen: HashMap<String, (bool, i64, i64, Option<String>)> = HashMap::new();
    let mut newest: Option<i64> = None;
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    let mut reached = false;
    'pages: while pages < max_pages {
        let (items, next) = github_app::hook_deliveries(app, cursor.as_deref()).await?;
        pages += 1;
        for item in items {
            let Some(id) = item["id"].as_i64() else { continue };
            let delivered = item["delivered_at"]
                .as_str()
                .and_then(|t| t.parse::<laravel::time::Timestamp>().ok())
                .map_or(0, |t| t.as_second());
            if mark.is_some_and(|m| id <= m) || delivered < since {
                reached = true;
                break 'pages;
            }
            newest = Some(newest.map_or(id, |n| n.max(id)));
            done.read += 1;
            let Some(guid) = item["guid"].as_str() else { continue };
            let ok = item["status_code"].as_i64().is_some_and(|c| (200..300).contains(&c));
            let installation = item["installation_id"].as_i64().map(|i| i.to_string());
            let entry = seen.entry(guid.to_string()).or_insert((false, id, id, installation));
            entry.0 |= ok;
            entry.2 = entry.2.min(id);
        }
        match next {
            Some(c) => cursor = Some(c),
            None => {
                reached = true;
                break;
            }
        }
    }
    done.partial = !reached;

    // Failed deliveries by installation, oldest first, for claimed installations not already redelivered
    let mut claims: HashMap<String, Claim> = HashMap::new();
    // Paid installations first (by claim, best first), each one's failed deliveries with their oldest attempt's ID
    type ByInstallation = BTreeMap<(std::cmp::Reverse<Claim>, String), Vec<(i64, Failed)>>;
    let mut by_installation: ByInstallation = BTreeMap::new();
    for (guid, (ok, id, oldest, installation)) in seen {
        if ok {
            continue;
        }
        let Some(installation) = installation else {
            done.skipped += 1;
            continue;
        };
        let claim = match claims.get(&installation) {
            Some(c) => *c,
            None => {
                let c = webhooks::claim(&installation).await?;
                claims.insert(installation.clone(), c);
                c
            }
        };
        let g = guid.clone();
        let asked: Option<i32> =
            db::query!("SELECT attempts FROM webhook_redeliveries WHERE guid = {g}").scalar().await?;
        // One already asked for is left to the retries below
        if !claim.claimed() || asked.is_some() {
            done.skipped += 1;
            continue;
        }
        by_installation
            .entry((std::cmp::Reverse(claim), installation.clone()))
            .or_default()
            .push((oldest, Failed { guid, id, installation }));
    }
    // Redeliveries GitHub refused on earlier runs first, up to 3 tries each
    let mut chosen: Vec<Failed> = db::query!(
        "SELECT guid, delivery_id FROM webhook_redeliveries WHERE error IS NOT NULL AND attempts < {REDELIVERY_TRIES} \
         ORDER BY requested_at LIMIT {REDELIVERIES_PER_RUN}"
    )
    .select()
    .await?
    .iter()
    .map(|r| Ok(Failed { guid: r.try_get("guid")?, id: r.try_get("delivery_id")?, installation: String::new() }))
    .collect::<laravel::Result<_>>()?;
    for list in by_installation.values_mut() {
        list.sort_by_key(|(oldest, _)| *oldest);
        let room = REDELIVERIES_PER_RUN.saturating_sub(chosen.len());
        let take = list.len().min(REDELIVERIES_PER_INSTALLATION).min(room);
        done.left += list.len() - take;
        chosen.extend(list.drain(..take).map(|(_, f)| f));
    }
    for f in chosen {
        let (guid, id) = (f.guid.clone(), f.id);
        let error = match github_app::redeliver(app, id).await {
            Ok(()) => {
                done.redelivered += 1;
                tracing::info!(
                    forge = "github",
                    guid,
                    delivery_id = id,
                    installation = f.installation,
                    "failed webhook delivery redelivered"
                );
                None
            }
            Err(e) => {
                done.refused += 1;
                tracing::warn!(forge = "github", guid, delivery_id = id, error = %e, "redelivering a failed webhook delivery was refused");
                Some(e.to_string())
            }
        };
        db::query!(
            "INSERT INTO webhook_redeliveries (guid, delivery_id, error) VALUES ({guid}, {id}, {error}) \
             ON CONFLICT (guid) DO UPDATE SET delivery_id = EXCLUDED.delivery_id, error = EXCLUDED.error, \
               attempts = webhook_redeliveries.attempts + 1, requested_at = now()"
        )
        .insert()
        .await?;
    }
    if let Some(newest) = newest {
        db::query!(
            "INSERT INTO webhook_redelivery_marks (name, delivery_id) VALUES ('github', {newest}) \
             ON CONFLICT (name) DO UPDATE SET delivery_id = GREATEST(webhook_redelivery_marks.delivery_id, \
               EXCLUDED.delivery_id), updated_at = now()"
        )
        .insert()
        .await?;
    }
    db::query!("DELETE FROM webhook_redeliveries WHERE requested_at < now() - interval '7 days'").delete().await?;
    db::query!("DELETE FROM webhook_deliveries_seen WHERE seen_at < now() - interval '3 days'").delete().await?;
    Ok(done)
}

/// Every ten minutes: [`redeliver_failed`], with its heartbeat ([`health`]).
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RedeliverFailedWebhooks;

#[job]
impl RedeliverFailedWebhooks {
    async fn handle(self, app: laravel::config::Section<GithubApp>) -> laravel::Result<()> {
        use crate::heartbeat::{Heartbeat, push};
        if !github_app::configured(&app) {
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
                    skipped = r.skipped,
                    left = r.left,
                    partial = r.partial,
                    "webhook redelivery check"
                );
                health(r)
            }
            Err(e) => Err(e.to_string()),
        };
        push(Heartbeat::WebhookRedelivery, health).await;
        result.map(|_| ())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(DrainDeferredWebhooks).every_minute().without_overlapping();
    schedule.job(RedeliverFailedWebhooks).every_ten_minutes().without_overlapping();
}
