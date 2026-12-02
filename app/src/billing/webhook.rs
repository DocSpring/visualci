//! Stripe's webhook (`POST /webhooks/stripe`), ported from today's server. Every event is safe to receive twice.
//!
//! - `checkout.session.completed`: a subscription moves the organization to Team; a paid pack adds its credits.
//! - `customer.subscription.updated`: active keeps it on Team; past due or unpaid shows a billing problem.
//! - `customer.subscription.deleted`: back to Free.
//! - `invoice.paid`: an automatic reload's credits (if the reload itself didn't record them), and any billing problem
//!   is over.
//! - `invoice.payment_failed`: shows the problem and pauses automatic reloads.
//!
//! Subscription events apply only to the organization's own subscription, and only when newer than the last one
//! applied: Stripe sends events in any order and retries them for days.

use hmac::{Hmac, Mac};
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};
use sha2::Sha256;

use super::{CREDIT_PACK, FREE, Stripe, TEAM, add_purchased_credits, plan_by_id};
use crate::notify::{self, Kind, To};

/// `POST /webhooks/stripe`.
pub async fn handle(
    stripe: laravel::config::Section<Stripe>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> laravel::Result<Json<Value>> {
    let Some(secret) = stripe.webhook_secret.as_deref().filter(|s| !s.is_empty()) else {
        return Err(laravel::abort(404));
    };
    let signature = headers.get("stripe-signature").and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !verify_signature(secret, signature, &body, laravel::now().timestamp().as_second()) {
        return Err(laravel::abort_with(401, "bad signature"));
    }
    let event: Value = serde_json::from_slice(&body).map_err(|e| laravel::abort_with(400, e.to_string()))?;
    let object = &event["data"]["object"];
    let text = |v: &Value| v.as_str().map(str::to_string);
    let kind = event["type"].as_str().unwrap_or_default();
    let Some(org_id) = org_for(object).await? else {
        return Ok(Json(json!({ "ignored": "not a VisualCI organization's" })));
    };
    let created = event["created"].as_i64().unwrap_or_default();
    match kind {
        "checkout.session.completed" if object["mode"] == "subscription" => {
            let subscription = text(&object["subscription"]);
            match which_subscription(org_id, subscription.as_deref()).await? {
                // A second checkout finished while the first is active (two tabs): keep the first, and say so
                Which::Other => {
                    record_payment_problem(
                        org_id,
                        "This organization has two Team subscriptions. Cancel one in Manage billing.",
                    )
                    .await?;
                }
                Which::Current if fresh_subscription_event(org_id, created).await? => {
                    set_plan(org_id, TEAM.id, text(&object["customer"]), subscription).await?;
                }
                Which::Current => {}
            }
        }
        "checkout.session.completed" if object["mode"] == "payment" && object["metadata"]["kind"] == "credit_pack" => {
            let packs: i64 = object["metadata"]["packs"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
            if packs == 0 {
                return Err(laravel::abort_with(400, "session without VisualCI metadata"));
            }
            if object["payment_status"] != "paid" {
                return Ok(Json(json!({ "ignored": "not paid" })));
            }
            let reference = format!("packs: {}", object["id"].as_str().unwrap_or_default());
            add_purchased_credits(org_id, packs * CREDIT_PACK.credits, &reference).await?;
        }
        "customer.subscription.updated" | "customer.subscription.deleted"
            if matches!(which_subscription(org_id, object["id"].as_str()).await?, Which::Other)
                || !fresh_subscription_event(org_id, created).await? =>
        {
            return Ok(Json(json!({ "ignored": "another subscription, or an older event" })));
        }
        "customer.subscription.updated" => match object["status"].as_str().unwrap_or_default() {
            "active" | "trialing" => set_plan(org_id, TEAM.id, text(&object["customer"]), text(&object["id"])).await?,
            "past_due" | "unpaid" => {
                record_payment_problem(
                    org_id,
                    "The Team subscription's last payment failed. Update the card in Manage billing.",
                )
                .await?;
            }
            _ => {}
        },
        "customer.subscription.deleted" => set_plan(org_id, FREE.id, None, None).await?,
        "invoice.paid" => {
            if object["metadata"]["kind"] == "auto_reload"
                && let Some(invoice) = object["id"].as_str()
            {
                add_purchased_credits(org_id, CREDIT_PACK.credits, &format!("auto-reload: {invoice}")).await?;
            }
            db::query!("UPDATE organizations SET billing_problem = NULL, updated_at = now() WHERE id = {org_id}")
                .update()
                .await?;
        }
        "invoice.payment_failed" => {
            let number = object["number"].as_str().unwrap_or("an invoice");
            // Stripe emails the failed payment itself; a declined automatic pack has its own email (the reload)
            record_payment_problem(
                org_id,
                &format!("Payment for {number} failed. Update the card in Manage billing, then turn reloads back on."),
            )
            .await?;
        }
        _ => return Ok(Json(json!({ "ignored": true }))),
    }
    Ok(Json(json!({ "ok": true })))
}

/// The organization a Stripe object belongs to: its `metadata[organization_id]`, else its customer's organization.
async fn org_for(object: &Value) -> laravel::Result<Option<i64>> {
    if let Some(id) = object["metadata"]["organization_id"].as_str().and_then(|s| s.parse::<i64>().ok()) {
        let exists: Option<i64> = db::query!("SELECT id FROM organizations WHERE id = {id}").scalar().await?;
        return Ok(exists);
    }
    let customer = object["customer"].as_str().or_else(|| object["customer"]["id"].as_str());
    let Some(customer) = customer else { return Ok(None) };
    db::query!("SELECT id FROM organizations WHERE stripe_customer_id = {customer}").scalar().await
}

/// Whether a subscription event created at `created` (Unix seconds) is newer than the last one applied, recording it
/// if so: an older one would undo a newer state (a late "active" after a cancellation).
async fn fresh_subscription_event(org_id: i64, created: i64) -> laravel::Result<bool> {
    let row: Option<i64> = db::query!(
        "UPDATE organizations SET stripe_event_at = to_timestamp({created}) \
         WHERE id = {org_id} AND (stripe_event_at IS NULL OR stripe_event_at <= to_timestamp({created})) RETURNING id"
    )
    .scalar()
    .await?;
    Ok(row.is_some())
}

/// What an event about subscription `id` may do: `Current` when it's the organization's subscription (or it has
/// none), `Other` when the organization pays through another one.
enum Which {
    Current,
    Other,
}

async fn which_subscription(org_id: i64, id: Option<&str>) -> laravel::Result<Which> {
    let current: Option<String> = db::query!("SELECT stripe_subscription_id FROM organizations WHERE id = {org_id}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    Ok(match current {
        Some(current) if Some(current.as_str()) != id => Which::Other,
        _ => Which::Current,
    })
}

/// Show a billing problem on the organization's pages, and pause automatic reloads.
///
/// # Errors
/// On a database error.
pub async fn record_payment_problem(org_id: i64, message: &str) -> laravel::Result<()> {
    db::query!(
        "UPDATE organizations SET billing_problem = {message}, reloads_paused_at = now(), updated_at = now() \
         WHERE id = {org_id}"
    )
    .update()
    .await?;
    tracing::warn!(org_id, message, "billing problem");
    Ok(())
}

/// Move the organization to a plan, with its Stripe customer and subscription; a change emails the billing contact.
async fn set_plan(
    org_id: i64,
    plan: &str,
    customer: Option<String>,
    subscription: Option<String>,
) -> laravel::Result<()> {
    let Some(before) = db::query!("SELECT plan FROM organizations WHERE id = {org_id}").scalar::<String>().await?
    else {
        return Ok(());
    };
    db::query!(
        "UPDATE organizations SET plan = {plan}, stripe_customer_id = COALESCE({customer}, stripe_customer_id), \
         stripe_subscription_id = {subscription}, updated_at = now() WHERE id = {org_id}"
    )
    .update()
    .await?;
    tracing::info!(org_id, plan, "plan changed");
    if before != plan {
        let kind =
            Kind::PlanChanged { from: plan_by_id(&before).name.to_string(), to: plan_by_id(plan).name.to_string() };
        let key = format!("plan_changed:{org_id}:{plan}:{}", laravel::now().timestamp().as_second());
        notify::queue(&kind, To::Billing(org_id), None, &key).await?;
    }
    Ok(())
}

/// Stripe's `t=<ts>,v1=<hmac>` signature, within five minutes of `now`, compared in constant time.
#[must_use]
pub fn verify_signature(secret: &str, header: &str, payload: &[u8], now: i64) -> bool {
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
