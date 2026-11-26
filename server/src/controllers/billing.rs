//! Credits: prepaid packs bought through Stripe Checkout. One credit is one rendered page or one diff; AI summaries
//! cost a few. Hash hits, unchanged snapshots and API calls are free.

use hmac::{Hmac, Mac};
use loco_rs::prelude::*;
use serde::Deserialize;
use sha2::Sha256;

use super::session::CurrentUser;
use crate::{
    models::{_entities::credit_transactions, organizations},
    settings::Settings,
};

/// (id, credits, price in US cents). Placeholder prices until render costs on the cluster are measured.
pub const PACKS: &[(&str, i64, i64)] =
    &[("small", 10_000, 1_000), ("medium", 100_000, 8_000), ("large", 1_000_000, 60_000)];

#[debug_handler]
async fn packs(CurrentUser(_user): CurrentUser, State(ctx): State<AppContext>) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let list: Vec<serde_json::Value> = PACKS
        .iter()
        .map(|(id, credits, cents)| serde_json::json!({ "id": id, "credits": credits, "price_cents": cents }))
        .collect();
    format::json(serde_json::json!({ "packs": list, "stripe_enabled": settings.stripe.is_some() }))
}

#[derive(Deserialize)]
struct CheckoutParams {
    pack: String,
}

#[debug_handler]
async fn checkout(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Json(p): Json<CheckoutParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let Some(stripe) = settings.stripe.as_ref() else {
        return bad_request("billing isn't configured");
    };
    let org = organizations::Model::find_by_slug(&ctx.db, &org).await.map_err(|_| Error::NotFound)?;
    if org.role_of(&ctx.db, user.id).await?.is_none() {
        return not_found();
    }
    let Some((id, credits, cents)) = PACKS.iter().find(|(id, _, _)| *id == p.pack) else {
        return bad_request("unknown pack");
    };
    let base = format!("{}/{}/billing", settings.public_url, org.slug);
    let form = [
        ("mode", "payment".to_string()),
        ("success_url", format!("{base}?purchase=success")),
        ("cancel_url", format!("{base}?purchase=cancelled")),
        ("client_reference_id", org.id.to_string()),
        ("customer_email", user.email.clone()),
        ("line_items[0][quantity]", "1".to_string()),
        ("line_items[0][price_data][currency]", "usd".to_string()),
        ("line_items[0][price_data][unit_amount]", cents.to_string()),
        ("line_items[0][price_data][product_data][name]", format!("VisualCI credits ({credits})")),
        ("metadata[organization_id]", org.id.to_string()),
        ("metadata[credits]", credits.to_string()),
        ("metadata[pack]", (*id).to_string()),
    ];
    let response = reqwest::Client::new()
        .post("https://api.stripe.com/v1/checkout/sessions")
        .basic_auth(&stripe.secret_key, Some(""))
        .form(&form)
        .send()
        .await
        .map_err(|e| Error::string(&format!("Stripe: {e}")))?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.map_err(|e| Error::string(&format!("Stripe: {e}")))?;
    if !status.is_success() {
        return Err(Error::string(&format!("Stripe: HTTP {status}: {}", body["error"]["message"])));
    }
    format::json(serde_json::json!({ "url": body["url"] }))
}

/// Stripe's webhook: adds credits when a Checkout session is paid. Idempotent per session.
#[debug_handler]
async fn webhook(
    State(ctx): State<AppContext>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let Some(stripe) = settings.stripe.as_ref() else {
        return not_found();
    };
    let signature = headers.get("stripe-signature").and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !verify_signature(&stripe.webhook_secret, signature, &body, chrono::Utc::now().timestamp()) {
        return unauthorized("bad signature");
    }
    let event: serde_json::Value = serde_json::from_slice(&body).map_err(|e| Error::BadRequest(e.to_string()))?;
    if event["type"] != "checkout.session.completed" {
        return format::json(serde_json::json!({ "ignored": true }));
    }
    let session = &event["data"]["object"];
    if session["payment_status"] != "paid" {
        return format::json(serde_json::json!({ "ignored": "unpaid" }));
    }
    let session_id = session["id"].as_str().unwrap_or_default().to_string();
    let org_id: i64 = session["metadata"]["organization_id"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
    let credits: i64 = session["metadata"]["credits"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
    if session_id.is_empty() || org_id == 0 || credits <= 0 {
        return bad_request("session without VisualCI metadata");
    }
    let reference = format!("stripe {session_id}");
    let seen = credit_transactions::Entity::find()
        .filter(credit_transactions::Column::Reference.eq(&reference))
        .one(&ctx.db)
        .await?
        .is_some();
    if !seen {
        organizations::Model::add_credits(&ctx.db, org_id, credits, "purchase", Some(&reference)).await?;
    }
    format::json(serde_json::json!({ "ok": true }))
}

/// Stripe's `t=<ts>,v1=<hmac>` signature, within five minutes of `now`.
fn verify_signature(secret: &str, header: &str, payload: &[u8], now: i64) -> bool {
    let mut timestamp = None;
    let mut signatures = Vec::new();
    for part in header.split(',') {
        match part.split_once('=') {
            Some(("t", t)) => timestamp = t.parse::<i64>().ok(),
            Some(("v1", s)) => signatures.push(s.to_string()),
            _ => {}
        }
    }
    let Some(t) = timestamp else { return false };
    if (now - t).abs() > 300 {
        return false;
    }
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else { return false };
    mac.update(format!("{t}.").as_bytes());
    mac.update(payload);
    let expected = hex::encode(mac.finalize().into_bytes());
    signatures
        .iter()
        .any(|s| s.len() == expected.len() && s.bytes().zip(expected.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0)
}

pub fn routes() -> Routes {
    Routes::new()
        .add("/api/ui/billing/packs", get(packs))
        .add("/api/ui/orgs/{org}/billing/checkout", post(checkout))
        .add("/webhooks/stripe", post(webhook))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_stripe_signatures() {
        let payload = br#"{"id":"evt_1"}"#;
        let mut mac = Hmac::<Sha256>::new_from_slice(b"whsec_test").unwrap();
        mac.update(b"1000.");
        mac.update(payload);
        let sig = hex::encode(mac.finalize().into_bytes());
        assert!(verify_signature("whsec_test", &format!("t=1000,v1={sig}"), payload, 1100));
        assert!(!verify_signature("whsec_test", &format!("t=1000,v1={sig}"), payload, 2000));
        assert!(!verify_signature("other", &format!("t=1000,v1={sig}"), payload, 1100));
    }
}
