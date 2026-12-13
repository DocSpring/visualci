//! Delivering projects' webhook events (`domain::project_webhooks`), and their review reminders to Slack
//! (`domain::slack`, unsigned). Each delivery is claimed just before it's sent (its `due_at` moves past the time one
//! send can take, so two runs never send it at once and a crashed run's claim lapses), posted with a 10-second limit
//! and no redirects, and on anything but a 2xx tried again after 1, 5, 30 and 120 minutes: five attempts, then it's
//! failed. A project whose webhook (or Slack webhook) was removed since skips what's left, and finished deliveries are
//! deleted after 30 days (all but each project's newest of each kind).
//!
//! The heartbeat checks VisualCI's side only: it fails when a delivery has been due for half an hour without an
//! attempt (the job isn't running), never because a team's endpoint is down. The exception is our own: a feedback
//! report not delivered within 10 minutes fails it too (`domain::feedback_events`), whatever the cause.

use std::net::SocketAddr;

use hmac::{Hmac, Mac};
use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use sha2::Sha256;

use crate::forge::outbound::is_public;
use crate::heartbeat::{self, Heartbeat};

/// Wait before each retry, in minutes, after attempts 1 to 4.
const BACKOFF_MINUTES: [i32; 4] = [1, 5, 30, 120];
/// Attempts before a delivery fails.
const ATTEMPTS: i32 = 5;
/// How long a claimed delivery waits before another run may take it: far longer than one send can take.
const CLAIM_MINUTES: i32 = 10;
/// How long a due delivery may wait without an attempt before the heartbeat fails.
pub const STALE_SECONDS: i64 = 30 * 60;

/// Send due deliveries, up to 50 a run.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DeliverWebhooks;

#[job]
impl DeliverWebhooks {
    async fn handle(self) -> laravel::Result<()> {
        use crate::domain::feedback_events as feedback;
        // Reports the listener missed (a deploy, an error) are queued here, and marked once delivered
        let delivered = match feedback::queue_waiting().await {
            Ok(_) => deliver().await,
            Err(e) => Err(e),
        };
        let health = match &delivered {
            Err(e) => Err(e.to_string()),
            Ok(_) => match (feedback::mark_notified().await, oldest_due_seconds().await) {
                (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
                (Ok(_), Ok(waited)) if waited > STALE_SECONDS => {
                    Err(format!("a webhook delivery has been due for {waited}s"))
                }
                (Ok(_), Ok(_)) => match feedback::oldest_waiting_seconds().await {
                    Ok(waited) if waited > feedback::STALE_SECONDS => Err(format!(
                        "a feedback report has waited {waited}s for feedback.received (VISUALCI_STAFF_EVENTS_PROJECT and its webhook)"
                    )),
                    Ok(_) => Ok(()),
                    Err(e) => Err(e.to_string()),
                },
            },
        };
        heartbeat::push(Heartbeat::ProjectWebhooks, health).await;
        delivered.map(|_| ())
    }
}

/// Retries come due every minute.
#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(DeliverWebhooks).every_minute().without_overlapping().blocking();
}

/// How long the longest-due pending delivery has waited past its time, in seconds (0 with none).
///
/// # Errors
/// On a database error.
pub async fn oldest_due_seconds() -> laravel::Result<i64> {
    Ok(db::query!(
        "SELECT COALESCE(EXTRACT(EPOCH FROM now() - MIN(due_at)), 0)::BIGINT FROM webhook_deliveries \
         WHERE state = 'pending' AND due_at < now()"
    )
    .scalar::<i64>()
    .await?
    .unwrap_or(0))
}

/// The signature header's value for a body: `sha256=<hex HMAC-SHA256>`, as GitHub signs.
#[must_use]
pub fn signature(secret: &str, body: &[u8]) -> String {
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else { return String::new() };
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

/// The address to post to: the URL's host resolved, every address public (outside production, any). The request
/// goes to this address, so a host that resolves differently a moment later can't redirect it.
async fn public_address(url: &url::Url) -> Result<(Option<String>, SocketAddr), String> {
    let port = url.port_or_known_default().ok_or("no port")?;
    let local = !laravel::config().app.env.is_production();
    let check = |addr: SocketAddr| {
        if local || is_public(addr.ip()) { Ok(addr) } else { Err(format!("{} is a private address", addr.ip())) }
    };
    let host = match url.host() {
        Some(url::Host::Ipv4(ip)) => return Ok((None, check(SocketAddr::new(ip.into(), port))?)),
        Some(url::Host::Ipv6(ip)) => return Ok((None, check(SocketAddr::new(ip.into(), port))?)),
        Some(url::Host::Domain(host)) => host.to_string(),
        None => return Err("no host".into()),
    };
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|e| format!("{host} didn't resolve: {e}"))?
        .collect();
    // Every address must be public, so the one reqwest is pinned to is
    for addr in &addrs {
        check(*addr).map_err(|why| format!("{host} resolves to {why}"))?;
    }
    let first = addrs.into_iter().next().ok_or_else(|| format!("{host} has no address"))?;
    Ok((Some(host), first))
}

/// Post one delivery: `Ok(status)` with the endpoint's answer, `Err(why)` when it couldn't be posted. With a secret
/// it's a webhook's (signed, with VisualCI's headers); without, a Slack reminder, checked as a Slack URL.
async fn post(url: &str, secret: Option<&str>, id: i64, event: &str, body: &[u8]) -> Result<u16, String> {
    let parsed = match secret {
        Some(_) => crate::domain::project_webhooks::check_url(url)?,
        None => crate::domain::slack::check_url(url)?,
    };
    let (domain, addr) = public_address(&parsed).await?;
    // No proxy: a proxy would resolve the name itself, past the check
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10))
        .user_agent("VisualCI-Webhook/1");
    if let Some(domain) = &domain {
        builder = builder.resolve(domain, addr);
    }
    let client = builder.build().map_err(|e| e.to_string())?;
    let mut request = client.post(parsed).header("content-type", "application/json");
    if let Some(secret) = secret {
        request = request
            .header("x-visualci-event", event)
            .header("x-visualci-delivery", id.to_string())
            .header("x-visualci-signature-256", signature(secret, body));
    }
    let response = request.body(body.to_vec()).send().await.map_err(|e| e.to_string())?;
    Ok(response.status().as_u16())
}

/// Send what's due. Returns how many were delivered.
///
/// # Errors
/// On a database error.
pub async fn deliver() -> laravel::Result<usize> {
    // Finished deliveries are kept 30 days, for support, and each project's newest of each kind (its webhook's, its
    // Slack reminders) for as long as it's the newest: its settings show the last delivery
    db::query!(
        "DELETE FROM webhook_deliveries d WHERE d.state <> 'pending' AND d.updated_at < now() - interval '30 days' \
           AND d.id < (SELECT MAX(n.id) FROM webhook_deliveries n WHERE n.project_id = d.project_id \
             AND split_part(n.event, '.', 1) = split_part(d.event, '.', 1))"
    )
    .update()
    .await?;
    let mut sent = 0;
    for _ in 0..50 {
        let claim = CLAIM_MINUTES;
        let Some(r) = db::query!(
            "UPDATE webhook_deliveries SET attempts = attempts + 1, due_at = now() + make_interval(mins => {claim}), \
               updated_at = now() WHERE id = ( \
               SELECT id FROM webhook_deliveries WHERE state = 'pending' AND due_at <= now() \
               ORDER BY due_at, id LIMIT 1 FOR UPDATE SKIP LOCKED) \
             RETURNING id, project_id, event, payload, attempts"
        )
        .select_one()
        .await?
        else {
            break;
        };
        let (id, project_id): (i64, i64) = (r.try_get("id")?, r.try_get("project_id")?);
        let (event, attempts): (String, i32) = (r.try_get("event")?, r.try_get("attempts")?);
        let body = serde_json::to_vec(&r.try_get::<serde_json::Value>("payload")?).unwrap_or_default();
        let slack = event == crate::domain::slack::EVENT;
        let target = db::query!(
            "SELECT webhook_url, webhook_secret_enc, slack_webhook_enc, review_reminders FROM projects \
             WHERE id = {project_id}"
        )
        .select_one()
        .await?;
        // The webhook's URL and its secret, or for a Slack reminder the Slack URL (Slack signs nothing): `None` when
        // it was removed since (or reminders were turned off), `Some((_, None))` when `APP_KEY` no longer opens it
        let target = target.and_then(|t| {
            if slack {
                let on = t.try_get::<bool>("review_reminders").ok()?;
                let sealed = t.try_get::<Option<String>>("slack_webhook_enc").ok().flatten().filter(|_| on)?;
                return Some(crate::domain::slack::open(&sealed).map(|url| (url, None)));
            }
            let url = t.try_get::<Option<String>>("webhook_url").ok().flatten()?;
            let sealed = t.try_get::<Option<String>>("webhook_secret_enc").ok().flatten()?;
            Some(laravel::crypt::decrypt_string(&sealed).ok().map(|secret| (url, Some(secret))))
        });
        let (url, secret) = match target {
            Some(Some(target)) => target,
            unsendable => {
                // Removed since, or a URL or secret `APP_KEY` no longer opens (a new key)
                let (state, why) = match (unsendable, slack) {
                    (None, false) => ("skipped", "the webhook was removed"),
                    (None, true) => ("skipped", "the Slack webhook was removed, or review reminders turned off"),
                    (Some(_), false) => {
                        ("failed", "the webhook's secret can't be read (APP_KEY changed?): set it again")
                    }
                    (Some(_), true) => {
                        ("failed", "the Slack webhook URL can't be read (APP_KEY changed?): set it again")
                    }
                };
                db::query!(
                    "UPDATE webhook_deliveries SET state = {state}, last_error = {why}, updated_at = now() \
                     WHERE id = {id}"
                )
                .update()
                .await?;
                continue;
            }
        };
        let outcome = post(&url, secret.as_deref(), id, &event, &body).await;
        let status = outcome.as_ref().ok().map(|s| i32::from(*s));
        if matches!(outcome, Ok(200..=299)) {
            db::query!(
                "UPDATE webhook_deliveries SET state = 'sent', sent_at = now(), response_status = {status}, \
                   last_error = NULL, updated_at = now() WHERE id = {id}"
            )
            .update()
            .await?;
            sent += 1;
            continue;
        }
        let error = match &outcome {
            Ok(s) => format!("HTTP {s}"),
            Err(why) => why.clone(),
        };
        let state = if attempts >= ATTEMPTS { "failed" } else { "pending" };
        let wait = BACKOFF_MINUTES[usize::try_from(attempts - 1).unwrap_or(0).min(BACKOFF_MINUTES.len() - 1)];
        db::query!(
            "UPDATE webhook_deliveries SET state = {state}, response_status = {status}, last_error = {error}, \
               due_at = now() + make_interval(mins => {wait}), updated_at = now() WHERE id = {id}"
        )
        .update()
        .await?;
        tracing::info!(delivery = id, project = project_id, %error, attempts, "a webhook delivery wasn't accepted");
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_as_github_does() {
        // GitHub's documented example: secret "It's a Secret to Everybody", body "Hello, World!"
        assert_eq!(
            signature("It's a Secret to Everybody", b"Hello, World!"),
            "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17"
        );
    }
}
