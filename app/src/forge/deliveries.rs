//! GitHub App deliveries that can't be acted on at once (sc-9144). GitHub never redelivers a delivery on its own, so
//! nothing a claimed installation sends is refused:
//!
//! - over its rate limit, a verified delivery is kept in `deferred_webhooks` ([`defer`]) and acted on later at the
//!   allowed rate ([`DrainDeferredWebhooks`]: queued when one is kept, and every minute while any wait). What's kept is
//!   capped in bytes per installation and in total (`VISUALCI_GITHUB_WEBHOOKS_DEFERRED_*`): past a cap the delivery is
//!   dropped with an error in the log. `/status` reports `oldest_deferred_webhook_seconds`.
//! - a delivery that never reached the app (a deploy, an outage, an error) is found every ten minutes in the App's
//!   delivery log and redelivered once ([`RedeliverFailedWebhooks`]), for claimed installations only, with
//!   `VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_URL` saying each run worked.
//!
//! An unclaimed installation's deliveries over its limit are dropped instead (`webhooks::admit`).

use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use serde_json::{Value, json};

use super::github_app;
use super::webhooks;
use crate::config::{GithubApp, Limits};

const MB: i64 = 1024 * 1024;

/// Keep a verified delivery to act on later. Returns what happened, for the delivery's log on GitHub (answered 202).
///
/// # Errors
/// On a database or queue error.
pub async fn defer(
    limits: &Limits,
    installation: &str,
    delivery: &str,
    kind: &str,
    body: &[u8],
) -> laravel::Result<Value> {
    let payload = String::from_utf8_lossy(body).into_owned();
    let bytes = i64::try_from(payload.len()).unwrap_or(i64::MAX);
    let id = installation.to_string();
    let row = db::query!(
        "SELECT COALESCE((SELECT SUM(bytes) FROM deferred_webhooks WHERE installation_id = {id}), 0)::BIGINT AS mine, \
           COALESCE((SELECT SUM(bytes) FROM deferred_webhooks), 0)::BIGINT AS all_kept"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::Error::msg("no sums"))?;
    let (mine, all): (i64, i64) = (row.try_get("mine")?, row.try_get("all_kept")?);
    let per_installation = i64::try_from(limits.webhooks_deferred_per_installation_mb).unwrap_or(i64::MAX / MB) * MB;
    let total = i64::try_from(limits.webhooks_deferred_total_mb).unwrap_or(i64::MAX / MB) * MB;
    if mine + bytes > per_installation || all + bytes > total {
        tracing::error!(
            forge = "github",
            installation,
            delivery,
            kind,
            kept_for_installation = mine,
            kept_in_total = all,
            "a claimed installation's delivery was dropped: over its rate limit, and the deliveries kept for later are \
             at their cap"
        );
        return Ok(json!({ "dropped": "over the limit, and the deliveries kept for later are at their cap" }));
    }
    let (delivery_id, kind_s) = (delivery.to_string(), kind.to_string());
    db::query!(
        "INSERT INTO deferred_webhooks (installation_id, delivery, kind, payload, bytes) \
         VALUES ({id}, {delivery_id}, {kind_s}, {payload}, {bytes}) ON CONFLICT DO NOTHING"
    )
    .insert()
    .await?;
    tracing::warn!(forge = "github", installation, delivery, kind, "webhook delivery kept for later: over the limit");
    DrainDeferredWebhooks.dispatch().await?;
    Ok(json!({ "deferred": "over the limit: kept, and acted on shortly" }))
}

/// How many kept deliveries one drain reads at a time, and how often one is tried before it's dropped.
const DRAIN_BATCH: i64 = 100;
const MAX_ATTEMPTS: i32 = 5;

/// What a drain did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Drained {
    pub processed: usize,
    pub failed: usize,
    /// Left for a later run: their installation is still over its limit.
    pub waiting: usize,
}

/// Act on kept deliveries, oldest first, each counted against its installation's limit as a new delivery is: an
/// installation still over its limit keeps the rest of its deliveries for the next run. A delivery that fails is tried
/// again on later runs, then dropped with an error after [`MAX_ATTEMPTS`].
///
/// # Errors
/// On a database error.
pub async fn drain(app: &GithubApp, limits: &Limits) -> laravel::Result<Drained> {
    let mut drained = Drained::default();
    let mut blocked: HashSet<String> = HashSet::new();
    let mut after = 0i64;
    loop {
        let rows = db::query!(
            "SELECT id, installation_id, delivery, kind, payload, attempts FROM deferred_webhooks \
             WHERE id > {after} ORDER BY id LIMIT {DRAIN_BATCH}"
        )
        .select()
        .await?;
        if rows.is_empty() {
            break;
        }
        for r in &rows {
            let (id, installation, delivery, kind): (i64, String, String, String) =
                (r.try_get("id")?, r.try_get("installation_id")?, r.try_get("delivery")?, r.try_get("kind")?);
            after = id;
            if blocked.contains(&installation) {
                drained.waiting += 1;
                continue;
            }
            let scope = (!installation.is_empty()).then_some(installation.as_str());
            if webhooks::admit(limits, &kind, scope, true).await == webhooks::Admission::Over {
                blocked.insert(installation);
                drained.waiting += 1;
                continue;
            }
            let payload: String = r.try_get("payload")?;
            let attempts: i32 = r.try_get("attempts")?;
            let outcome = match serde_json::from_str::<Value>(&payload) {
                Ok(event) => webhooks::process(app, &kind, &event, true).await,
                Err(e) => Err(laravel::Error::msg(e.to_string())),
            };
            match outcome {
                Ok(outcome) => {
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
                    db::query!("UPDATE deferred_webhooks SET attempts = attempts + 1 WHERE id = {id}").update().await?;
                    tracing::warn!(forge = "github", kind, delivery, error = %e, "kept webhook delivery failed: trying again later");
                    drained.failed += 1;
                }
            }
        }
    }
    Ok(drained)
}

/// Act on the deliveries kept over the limit ([`drain`]). Queued when one is kept (debounced: a burst makes one run),
/// and every minute; one run at a time.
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
            tracing::info!(processed = d.processed, failed = d.failed, waiting = d.waiting, "kept webhook deliveries");
        }
        Ok(())
    }
}

/// How far back the redelivery check looks, how many pages of the delivery log it reads (100 each), and how many it
/// redelivers in one run.
pub const REDELIVERY_WINDOW_HOURS: i64 = 24;
pub const REDELIVERY_PAGES: usize = 10;
pub const REDELIVERIES_PER_RUN: usize = 50;

/// What a redelivery run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Redelivered {
    pub read: usize,
    pub redelivered: usize,
    /// Failed deliveries left alone: an unclaimed installation's, or one already redelivered.
    pub skipped: usize,
    /// The window wasn't read to its end: more pages than [`REDELIVERY_PAGES`].
    pub partial: bool,
}

/// Read the App's delivery log for the last [`REDELIVERY_WINDOW_HOURS`] and ask GitHub to redeliver each delivery that
/// never got a 2xx (in any attempt) for a claimed installation, once per delivery (`webhook_redeliveries`), at most
/// [`REDELIVERIES_PER_RUN`] a run. Attempts GitHub logged as redeliveries count as attempts of the same delivery
/// (their GUID).
///
/// # Errors
/// When GitHub can't be read, or on a database error.
pub async fn redeliver_failed(app: &GithubApp) -> laravel::Result<Redelivered> {
    let since = laravel::now().timestamp().as_second() - REDELIVERY_WINDOW_HOURS * 3600;
    let mut done = Redelivered::default();
    // GUID -> (succeeded in some attempt, newest attempt's ID, installation)
    let mut seen: HashMap<String, (bool, i64, Option<String>)> = HashMap::new();
    let mut order = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    'pages: loop {
        if pages == REDELIVERY_PAGES {
            done.partial = true;
            break;
        }
        let (items, next) = github_app::hook_deliveries(app, cursor.as_deref()).await?;
        pages += 1;
        for item in items {
            let delivered = item["delivered_at"]
                .as_str()
                .and_then(|t| t.parse::<laravel::time::Timestamp>().ok())
                .map_or(0, |t| t.as_second());
            if delivered < since {
                break 'pages;
            }
            done.read += 1;
            let (Some(guid), Some(id)) = (item["guid"].as_str(), item["id"].as_i64()) else { continue };
            let ok = item["status_code"].as_i64().is_some_and(|c| (200..300).contains(&c));
            let installation = item["installation_id"].as_i64().map(|i| i.to_string());
            let entry = seen.entry(guid.to_string()).or_insert_with(|| {
                order.push(guid.to_string());
                (false, id, installation)
            });
            entry.0 |= ok;
        }
        match next {
            Some(c) => cursor = Some(c),
            None => break,
        }
    }
    let mut claimed: HashMap<String, bool> = HashMap::new();
    for guid in order {
        let Some((ok, id, installation)) = seen.get(&guid).cloned() else { continue };
        if ok {
            continue;
        }
        let already: Option<bool> =
            db::query!("SELECT EXISTS (SELECT 1 FROM webhook_redeliveries WHERE guid = {guid})").scalar().await?;
        let is_claimed = match &installation {
            Some(i) => match claimed.get(i) {
                Some(c) => *c,
                None => {
                    let c = webhooks::claimed(i).await?;
                    claimed.insert(i.clone(), c);
                    c
                }
            },
            None => false,
        };
        if already.unwrap_or(false) || !is_claimed {
            done.skipped += 1;
            continue;
        }
        if done.redelivered == REDELIVERIES_PER_RUN {
            done.partial = true;
            break;
        }
        github_app::redeliver(app, id).await?;
        db::query!(
            "INSERT INTO webhook_redeliveries (guid, delivery_id) VALUES ({guid}, {id}) ON CONFLICT (guid) DO NOTHING"
        )
        .insert()
        .await?;
        tracing::info!(forge = "github", guid, delivery_id = id, installation, "failed webhook delivery redelivered");
        done.redelivered += 1;
    }
    db::query!("DELETE FROM webhook_redeliveries WHERE requested_at < now() - interval '7 days'").delete().await?;
    Ok(done)
}

/// Every ten minutes: [`redeliver_failed`], with its heartbeat.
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
        let result = super::calls::in_job("RedeliverFailedWebhooks", redeliver_failed(&app)).await;
        let health = match &result {
            Ok(r) => {
                tracing::info!(
                    read = r.read,
                    redelivered = r.redelivered,
                    skipped = r.skipped,
                    partial = r.partial,
                    "webhook redelivery check"
                );
                Ok(())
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
