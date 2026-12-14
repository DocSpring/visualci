//! Postmark's bounce webhook (`POST /webhooks/postmark`): what happened to the mail we sent, so a bounced address stops
//! getting it and its person sees why (Postmark's weekly digest, 14 Dec 2026: 11 of 102 emails bounced).
//!
//! - A hard bounce or a spam complaint (or anything Postmark marks inactive) stops the address: only security emails
//!   (a CLI sign-in, a new token, the billing address moved) still go.
//! - Three transient bounces in a row (the server deferred it, a soft bounce, a DNS error) pause optional emails (the
//!   ones a preference can turn off: low credits, receipts, review reminders) for [`PAUSE_DAYS`]; then they resume on
//!   their own. A delivery in between starts the count again.
//!
//! Each address with something to show is a row of `mail_holds`. Postmark has no signature: the webhook's URL carries
//! basic auth, whose password is `VISUALCI_POSTMARK_WEBHOOK_SECRET`. Postmark retries a delivery, so a bounce whose ID
//! the row already has changes nothing. The account page names the address, what happened and when, with "Send
//! again" ([`send_again`]), which clears the row and, for a stopped address, reactivates it at Postmark.

use base64::Engine;
use laravel::db;
use laravel::http::client;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::Kind;
use crate::config::Postmark;

/// How many transient bounces in a row pause optional emails.
pub const TRANSIENT_LIMIT: i32 = 3;
/// How long the pause lasts.
pub const PAUSE_DAYS: i32 = 7;

/// `POST /webhooks/postmark`.
pub async fn webhook(
    postmark: laravel::config::Section<Postmark>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> laravel::Result<Json<Value>> {
    let Some(secret) = postmark.webhook_secret.as_deref().filter(|s| !s.is_empty()) else {
        return Err(laravel::abort(404));
    };
    let given = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(basic_password);
    if !given.is_some_and(|p| same(&p, secret)) {
        return Err(laravel::abort_with(401, "bad credentials"));
    }
    let event: Value = serde_json::from_slice(&body).map_err(|e| laravel::abort_with(400, e.to_string()))?;
    Ok(Json(json!({ "result": record(&event).await? })))
}

/// Whether two secrets are equal, in time that doesn't depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The password of an `Authorization: Basic …` header.
fn basic_password(header: &str) -> Option<String> {
    let encoded = header.strip_prefix("Basic ")?;
    let plain = base64::engine::general_purpose::STANDARD.decode(encoded.trim()).ok()?;
    let plain = String::from_utf8(plain).ok()?;
    plain.split_once(':').map(|(_, p)| p.to_string())
}

/// What one of Postmark's webhook records does: `stopped`, `transient`, `paused`, `delivered` or `ignored`.
///
/// # Errors
/// On a database error.
pub async fn record(event: &Value) -> laravel::Result<&'static str> {
    let text = |k: &str| event[k].as_str().unwrap_or_default();
    match text("RecordType") {
        "Delivery" => {
            let address = text("Recipient").trim().to_lowercase();
            db::query!("UPDATE mail_holds SET transient_streak = 0, updated_at = now() WHERE address = {address}")
                .update()
                .await?;
            Ok("delivered")
        }
        record @ ("Bounce" | "SpamComplaint") => {
            let address = text("Email").trim().to_lowercase();
            let (id, kind) = (event["ID"].as_i64(), text("Type"));
            let reason: String = match text("Description") {
                "" => text("Name").to_string(),
                d => d.chars().take(300).collect(),
            };
            let stopped = match (record, kind) {
                ("SpamComplaint", _) | (_, "SpamComplaint") => Some("complained"),
                (_, "HardBounce" | "BadEmailAddress" | "ManuallyDeactivated") => Some("bounced"),
                _ if event["Inactive"].as_bool() == Some(true) => Some("bounced"),
                _ => None,
            };
            if address.is_empty() {
                return Ok("ignored");
            }
            if let Some(stopped) = stopped {
                db::query!(
                    "INSERT INTO mail_holds (address, stopped, stopped_at, bounce_id, reason) \
                     VALUES ({address}, {stopped}, now(), {id}, {reason}) \
                     ON CONFLICT (address) DO UPDATE SET stopped = EXCLUDED.stopped, stopped_at = now(), \
                       bounce_id = EXCLUDED.bounce_id, reason = EXCLUDED.reason, transient_streak = 0, \
                       paused_until = NULL, updated_at = now()"
                )
                .insert()
                .await?;
                return Ok("stopped");
            }
            if !matches!(kind, "Transient" | "SoftBounce" | "DnsError" | "Blocked") {
                return Ok("ignored");
            }
            let (limit, days) = (TRANSIENT_LIMIT, PAUSE_DAYS);
            let paused: Option<bool> = db::query!(
                "INSERT INTO mail_holds (address, bounce_id, reason, transient_streak) \
                 VALUES ({address}, {id}, {reason}, 1) \
                 ON CONFLICT (address) DO UPDATE SET \
                   transient_streak = CASE WHEN mail_holds.transient_streak + 1 >= {limit} THEN 0 \
                     ELSE mail_holds.transient_streak + 1 END, \
                   paused_until = CASE WHEN mail_holds.transient_streak + 1 >= {limit} \
                     THEN now() + make_interval(days => {days}::int) ELSE mail_holds.paused_until END, \
                   bounce_id = EXCLUDED.bounce_id, reason = EXCLUDED.reason, updated_at = now() \
                 WHERE mail_holds.bounce_id IS DISTINCT FROM EXCLUDED.bounce_id \
                 RETURNING paused_until > now() AS paused"
            )
            .scalar::<Option<bool>>()
            .await?
            .flatten();
            Ok(if paused == Some(true) { "paused" } else { "transient" })
        }
        _ => Ok("ignored"),
    }
}

/// Why an email to this address isn't sent, or None to send it.
///
/// # Errors
/// On a database error.
pub async fn held(address: &str, kind: &Kind) -> laravel::Result<Option<String>> {
    let address = address.trim().to_lowercase();
    let Some(row) =
        db::query!("SELECT stopped, reason, paused_until > now() AS paused FROM mail_holds WHERE address = {address}")
            .select_one()
            .await?
    else {
        return Ok(None);
    };
    let reason = row.try_get::<Option<String>>("reason")?.unwrap_or_default();
    let security =
        matches!(kind, Kind::DeviceSignIn { .. } | Kind::TokenCreated { .. } | Kind::BillingEmailChanged { .. });
    Ok(match row.try_get::<Option<String>>("stopped")? {
        Some(stopped) if !security => Some(format!("not sent: the address {stopped} ({reason})")),
        Some(_) => None,
        None if row.try_get::<Option<bool>>("paused")? == Some(true) && kind.preference().is_some() => Some(format!(
            "not sent: optional emails to this address are paused after {TRANSIENT_LIMIT} bounces ({reason})"
        )),
        None => None,
    })
}

/// What the account page shows about the person's address: None when nothing's held.
///
/// # Errors
/// On a database error.
pub async fn for_account(address: &str) -> laravel::Result<Option<Value>> {
    let address = address.trim().to_lowercase();
    let row = db::query!(
        "SELECT stopped, reason, stopped_at, paused_until, paused_until > now() AS paused \
         FROM mail_holds WHERE address = {address}"
    )
    .select_one()
    .await?;
    let Some(row) = row else { return Ok(None) };
    let rfc = |t: Option<laravel::time::Timestamp>| t.map(crate::domain::gallery::rfc3339);
    let reason = row.try_get::<Option<String>>("reason")?;
    Ok(match row.try_get::<Option<String>>("stopped")? {
        Some(stopped) => Some(json!({
            "address": address, "state": stopped, "reason": reason,
            "since": rfc(row.try_get::<Option<laravel::time::Timestamp>>("stopped_at")?),
        })),
        None if row.try_get::<Option<bool>>("paused")? == Some(true) => Some(json!({
            "address": address, "state": "paused", "reason": reason,
            "until": rfc(row.try_get::<Option<laravel::time::Timestamp>>("paused_until")?),
        })),
        None => None,
    })
}

/// "Send again": clear what's held for the address. A stopped address is reactivated at Postmark first, which
/// refuses some (a spam complaint, for one): then `Ok(Err(why))` and nothing changes.
///
/// # Errors
/// On a database error.
pub async fn send_again(address: &str, config: &Postmark) -> laravel::Result<Result<(), String>> {
    let address = address.trim().to_lowercase();
    let row = db::query!("SELECT stopped, bounce_id FROM mail_holds WHERE address = {address}").select_one().await?;
    let Some(row) = row else { return Ok(Ok(())) };
    let stopped = row.try_get::<Option<String>>("stopped")?.is_some();
    if let (true, Some(id), Some(token)) =
        (stopped, row.try_get::<Option<i64>>("bounce_id")?, config.token.as_deref().filter(|t| !t.is_empty()))
    {
        let response = client::put(format!("https://api.postmarkapp.com/bounces/{id}/activate"))
            .header("X-Postmark-Server-Token", token)
            .accept_json()
            .timeout(std::time::Duration::from_secs(10))
            .await?;
        if !response.successful() {
            let detail: Value = response.json().unwrap_or_default();
            let message = detail["Message"].as_str().unwrap_or("it didn't say why");
            return Ok(Err(format!("Postmark won't send to this address again yet: {message}")));
        }
    }
    db::query!("DELETE FROM mail_holds WHERE address = {address}").delete().await?;
    Ok(Ok(()))
}
