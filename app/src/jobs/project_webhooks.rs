//! Delivering projects' webhook events (`domain::project_webhooks`). Each delivery is claimed just before it's sent
//! (its `due_at` moves past the time one send can take, so two runs never send it at once and a crashed run's claim
//! lapses), posted with a 10-second limit and no redirects, and on anything but a 2xx tried again after 1, 5, 30 and
//! 120 minutes: five attempts, then it's failed. A project whose webhook was removed since skips what's left.
//!
//! The heartbeat checks VisualCI's side only: it fails when a delivery has been due for half an hour without an
//! attempt (the job isn't running), never because a team's endpoint is down.

use std::net::{IpAddr, SocketAddr};

use hmac::{Hmac, Mac};
use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use sha2::Sha256;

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
        let delivered = deliver().await;
        let health = match &delivered {
            Err(e) => Err(e.to_string()),
            Ok(_) => match oldest_due_seconds().await {
                Ok(waited) if waited > STALE_SECONDS => Err(format!("a webhook delivery has been due for {waited}s")),
                Ok(_) => Ok(()),
                Err(e) => Err(e.to_string()),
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

/// Whether an address is one a webhook may reach: not loopback, private, link-local, shared (CGNAT), unspecified,
/// multicast or documentation.
#[must_use]
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_documentation()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (b == 18 || b == 19)))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                || first == 0x2001 && v6.segments()[1] == 0x0db8)
        }
    }
}

/// The address to post to: the URL's host resolved, every address public (outside production, any). The request
/// goes to this address, so a host that resolves differently a moment later can't redirect it.
async fn public_address(url: &url::Url) -> Result<SocketAddr, String> {
    let host = url.host_str().ok_or("no host")?;
    let port = url.port_or_known_default().ok_or("no port")?;
    let addrs: Vec<SocketAddr> =
        tokio::net::lookup_host((host, port)).await.map_err(|e| format!("{host} didn't resolve: {e}"))?.collect();
    let local = !laravel::config().app.env.is_production();
    if !local && let Some(bad) = addrs.iter().find(|a| !public(a.ip())) {
        return Err(format!("{host} resolves to {}, a private address", bad.ip()));
    }
    addrs.into_iter().next().ok_or_else(|| format!("{host} has no address"))
}

/// Post one delivery: `Ok(status)` with the endpoint's answer, `Err(why)` when it couldn't be posted.
async fn post(url: &str, secret: &str, id: i64, event: &str, body: &[u8]) -> Result<u16, String> {
    let parsed = crate::domain::project_webhooks::check_url(url)?;
    let addr = public_address(&parsed).await?;
    let host = parsed.host_str().unwrap_or_default().to_string();
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10))
        .resolve(&host, addr)
        .user_agent("VisualCI-Webhook/1")
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .post(parsed)
        .header("content-type", "application/json")
        .header("x-visualci-event", event)
        .header("x-visualci-delivery", id.to_string())
        .header("x-visualci-signature-256", signature(secret, body))
        .body(body.to_vec())
        .send()
        .await
        .map_err(|e| e.to_string())?;
    Ok(response.status().as_u16())
}

/// Send what's due. Returns how many were delivered.
///
/// # Errors
/// On a database error.
pub async fn deliver() -> laravel::Result<usize> {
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
        let target = db::query!("SELECT webhook_url, webhook_secret_enc FROM projects WHERE id = {project_id}")
            .select_one()
            .await?;
        let target = target.and_then(|t| {
            let url = t.try_get::<Option<String>>("webhook_url").ok().flatten()?;
            let sealed = t.try_get::<Option<String>>("webhook_secret_enc").ok().flatten()?;
            Some((url, laravel::crypt::decrypt_string(&sealed).ok()))
        });
        let (url, secret) = match target {
            Some((url, Some(secret))) => (url, secret),
            unsendable => {
                // Removed since, or a secret `APP_KEY` no longer opens (a new key): nothing to sign it with
                let (state, why) = match unsendable {
                    None => ("skipped", "the webhook was removed"),
                    Some(_) => ("failed", "the webhook's secret can't be read (APP_KEY changed?): set it again"),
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
        let outcome = post(&url, &secret, id, &event, &body).await;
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

    #[test]
    fn only_public_addresses_are_reached() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!public(private.parse().unwrap()), "{private}");
        }
        for open in ["1.1.1.1", "140.82.112.3", "2606:4700:4700::1111"] {
            assert!(public(open.parse().unwrap()), "{open}");
        }
    }
}
