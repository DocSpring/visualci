//! Plans: Free (an allowance of renders each month, then builds stop until the month renews) and Team (a monthly
//! subscription through Stripe Checkout, with a larger allowance). A render is a PDF page VisualCI draws or a diff it
//! computes; pages and files it has seen before, unchanged snapshots and API calls are free.
//!
//! Renders past Team's allowance are recorded but not yet billed: that needs Stripe usage reporting and a spending
//! cap, which come with the first customer who gets near 100,000 renders a month.

use hmac::{Hmac, Mac};
use loco_rs::prelude::*;
use serde::Deserialize;
use sha2::Sha256;

use super::session::CurrentUser;
use crate::{
    models::organizations::{self, PLANS, TEAM},
    settings::{Settings, StripeSettings},
};

#[debug_handler]
async fn plans(State(ctx): State<AppContext>) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    format::json(serde_json::json!({ "plans": PLANS, "stripe_enabled": settings.stripe.is_some() }))
}

/// The organization, if the user is one of its owners or admins (they choose the plan and pay).
async fn billing_org(ctx: &AppContext, user_id: i64, slug: &str) -> Result<organizations::Model> {
    let org = organizations::Model::find_by_slug(&ctx.db, slug).await.map_err(|_| Error::NotFound)?;
    match org.role_of(&ctx.db, user_id).await?.as_deref() {
        Some("owner" | "admin") => Ok(org),
        Some(_) => Err(Error::Unauthorized("only owners and admins can change the plan".into())),
        None => Err(Error::NotFound),
    }
}

async fn stripe_post(stripe: &StripeSettings, path: &str, form: &[(&str, String)]) -> Result<serde_json::Value> {
    let response = reqwest::Client::new()
        .post(format!("https://api.stripe.com/v1/{path}"))
        .basic_auth(&stripe.secret_key, Some(""))
        .form(form)
        .send()
        .await
        .map_err(|e| Error::string(&format!("Stripe: {e}")))?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.map_err(|e| Error::string(&format!("Stripe: {e}")))?;
    if !status.is_success() {
        return Err(Error::string(&format!("Stripe: HTTP {status}: {}", body["error"]["message"])));
    }
    Ok(body)
}

#[derive(Deserialize)]
struct CheckoutParams {
    plan: String,
}

/// Stripe Checkout for the Team subscription, priced inline (no Stripe product to set up first).
#[debug_handler]
async fn checkout(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Json(p): Json<CheckoutParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let Some(stripe) = settings.stripe.as_ref() else {
        return bad_request("payments aren't set up yet");
    };
    if p.plan != TEAM.id {
        return bad_request("the only plan to subscribe to is team");
    }
    let org = billing_org(&ctx, user.id, &org).await?;
    if org.plan == TEAM.id {
        return bad_request("this organization is already on Team");
    }
    let base = format!("{}/{}/billing", settings.public_url, org.slug);
    let mut form = vec![
        ("mode", "subscription".to_string()),
        ("success_url", format!("{base}?checkout=success")),
        ("cancel_url", format!("{base}?checkout=cancelled")),
        ("client_reference_id", org.id.to_string()),
        ("line_items[0][quantity]", "1".to_string()),
        ("line_items[0][price_data][currency]", "usd".to_string()),
        ("line_items[0][price_data][unit_amount]", TEAM.price_cents.to_string()),
        ("line_items[0][price_data][recurring][interval]", "month".to_string()),
        ("line_items[0][price_data][product_data][name]", "VisualCI Team".to_string()),
        ("metadata[organization_id]", org.id.to_string()),
        ("subscription_data[metadata][organization_id]", org.id.to_string()),
    ];
    match &org.stripe_customer_id {
        Some(customer) => form.push(("customer", customer.clone())),
        None => form.push(("customer_email", user.email.clone())),
    }
    let body = stripe_post(stripe, "checkout/sessions", &form).await?;
    format::json(serde_json::json!({ "url": body["url"] }))
}

/// Stripe's customer portal: change the card, see invoices, cancel.
#[debug_handler]
async fn portal(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let Some(stripe) = settings.stripe.as_ref() else {
        return bad_request("payments aren't set up yet");
    };
    let org = billing_org(&ctx, user.id, &org).await?;
    let Some(customer) = org.stripe_customer_id.clone() else {
        return bad_request("this organization has no subscription");
    };
    let form = [("customer", customer), ("return_url", format!("{}/{}/billing", settings.public_url, org.slug))];
    let body = stripe_post(stripe, "billing_portal/sessions", &form).await?;
    format::json(serde_json::json!({ "url": body["url"] }))
}

async fn set_plan(
    ctx: &AppContext,
    org_id: i64,
    plan: &str,
    customer: Option<String>,
    subscription: Option<String>,
) -> Result<()> {
    let Some(org) = organizations::Entity::find_by_id(org_id).one(&ctx.db).await? else {
        return Ok(());
    };
    let mut a = org.into_active_model();
    a.plan = Set(plan.to_string());
    if customer.is_some() {
        a.stripe_customer_id = Set(customer);
    }
    a.stripe_subscription_id = Set(subscription);
    a.update(&ctx.db).await?;
    tracing::info!(org_id, plan, "plan changed");
    Ok(())
}

/// Stripe's webhook: a paid Checkout session moves the organization to Team; a subscription that ends moves it back
/// to Free. Repeated events change nothing more.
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
    let object = &event["data"]["object"];
    let org_id = |o: &serde_json::Value| -> i64 {
        o["metadata"]["organization_id"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0)
    };
    let text = |v: &serde_json::Value| v.as_str().map(str::to_string);
    match event["type"].as_str().unwrap_or_default() {
        "checkout.session.completed" if object["mode"] == "subscription" => {
            let id = org_id(object);
            if id == 0 {
                return bad_request("session without VisualCI metadata");
            }
            set_plan(&ctx, id, TEAM.id, text(&object["customer"]), text(&object["subscription"])).await?;
        }
        "customer.subscription.deleted" => {
            let id = org_id(object);
            if id != 0 {
                set_plan(&ctx, id, organizations::FREE.id, None, None).await?;
            }
        }
        _ => return format::json(serde_json::json!({ "ignored": true })),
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
        .add("/api/ui/billing/plans", get(plans))
        .add("/api/ui/orgs/{org}/billing/checkout", post(checkout))
        .add("/api/ui/orgs/{org}/billing/portal", post(portal))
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
