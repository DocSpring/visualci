//! Stripe's webhook (`POST /webhooks/stripe`), ported from today's server. Every event is safe to receive twice.
//!
//! - `checkout.session.completed`: a paid subscription moves the organization to Team (an unpaid one waits for
//!   `async_payment_succeeded`); a paid pack adds its credits.
//! - `checkout.session.async_payment_succeeded`: a pack paid by a method that settles later (a bank debit) adds its
//!   credits then.
//! - `customer.subscription.created` and `.updated`: active keeps it on Team (and records when a subscription set to
//!   cancel ends); past due or unpaid shows a billing problem.
//! - `customer.subscription.deleted`: back to Free.
//! - `invoice.paid`: an automatic reload's credits (if the reload itself didn't record them), and the billing problem
//!   that invoice caused is over (another problem stays).
//! - `invoice.payment_failed`: shows the problem and pauses automatic reloads, while Stripe says the invoice is still
//!   unpaid (a late delivery after it was paid or voided changes nothing).
//! - `charge.refunded`, `charge.dispute.created`: the payment's credits are taken back (its refunded share, or all of
//!   them for a dispute); `charge.dispute.closed` as won gives a dispute's credits back ([`super::reversals`]).
//!
//! Subscription events apply only to the organization's own subscription, and only when newer than the last one
//! applied: Stripe sends events in any order and retries them for days.

use hmac::{Hmac, Mac};
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};
use sha2::Sha256;

use super::{CREDIT_PACK, FREE, TEAM, plan_by_id};
use crate::config::Stripe;
use crate::domain::credits::add_purchased_credits;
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
    // A test-mode event never changes a live account's plans or credits, nor a live event a test one's.
    if let Some(live) = stripe.live()
        && event["livemode"].as_bool() != Some(live)
    {
        return Err(laravel::abort_with(400, "the event's livemode doesn't match the Stripe key"));
    }
    let object = &event["data"]["object"];
    let text = |v: &Value| v.as_str().map(str::to_string);
    let kind = event["type"].as_str().unwrap_or_default();
    let key = stripe.secret_key.as_deref().filter(|k| !k.is_empty());
    // A dispute names its charge but not the customer: the charge says whose it is.
    let disputed = match (kind.starts_with("charge.dispute."), key, object["charge"].as_str()) {
        (true, Some(key), Some(charge)) => Some(super::stripe::get(key, &format!("charges/{charge}"), &[]).await?),
        _ => None,
    };
    let Some(org_id) = org_for(disputed.as_ref().unwrap_or(object)).await? else {
        return Ok(Json(json!({ "ignored": "not a VisualCI organization's" })));
    };
    let created = event["created"].as_i64().unwrap_or_default();
    let plan: String =
        db::query!("SELECT plan FROM organizations WHERE id = {org_id}").scalar().await?.unwrap_or_default();
    // Staff organizations aren't billed: their plan is set by hand, and no subscription event changes it or shows them
    // a problem.
    let subscription_kind = kind.starts_with("customer.subscription.") || object["mode"] == "subscription";
    if plan == crate::billing::STAFF.id && subscription_kind {
        return Ok(Json(json!({ "ignored": "a Staff organization" })));
    }
    match kind {
        "checkout.session.completed" | "checkout.session.async_payment_succeeded"
            if object["mode"] == "subscription" =>
        {
            // Team starts once the first payment is in: a bank debit completes Checkout unpaid, and one that then fails
            // would otherwise give a month's allowance for nothing, again with each new Checkout.
            if !matches!(object["payment_status"].as_str(), Some("paid" | "no_payment_required")) {
                return Ok(Json(json!({ "ignored": "not paid" })));
            }
            let subscription = text(&object["subscription"]);
            match which_subscription(org_id, subscription.as_deref()).await? {
                // A second checkout finished while the first is active (two tabs): keep the first, and say so
                Which::Other => {
                    record_payment_problem(org_id, TWO_SUBSCRIPTIONS).await?;
                }
                Which::Current => {
                    // The subscription's own billing anchor, so Team's first period starts on the day Stripe bills
                    // from, not when this event was stamped (a minute either side of midnight is another day).
                    // The subscription as Stripe has it now: its billing anchor, so Team's first period starts on the
                    // day Stripe bills from (not when this event was stamped, a minute either side of midnight), and a
                    // cancellation set before the first payment went through.
                    let sub = match (key, subscription.as_deref()) {
                        (Some(key), Some(id)) => {
                            Some(super::stripe::get(key, &format!("subscriptions/{id}"), &[]).await?)
                        }
                        _ => None,
                    };
                    let change = Change::Plan {
                        plan: TEAM.id,
                        customer: text(&object["customer"]),
                        subscription,
                        anchor: sub.as_ref().and_then(|s| s["billing_cycle_anchor"].as_i64()),
                        ends: sub.as_ref().and_then(cancelling_until),
                    };
                    subscription_event(org_id, created, change).await?;
                }
            }
        }
        "checkout.session.completed" | "checkout.session.async_payment_succeeded"
            if object["mode"] == "payment" && object["metadata"]["kind"] == "credit_pack" =>
        {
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
        "customer.subscription.created" | "customer.subscription.updated" | "customer.subscription.deleted"
            if matches!(which_subscription(org_id, object["id"].as_str()).await?, Which::Other) =>
        {
            return Ok(Json(json!({ "ignored": "another subscription" })));
        }
        "customer.subscription.created" | "customer.subscription.updated" => {
            // Moving to Team waits for the first payment, as Checkout does: a subscription can be active while a bank
            // debit is still processing, and one that then fails would have had a month's allowance for nothing.
            if plan != TEAM.id
                && matches!(object["status"].as_str(), Some("active" | "trialing"))
                && let (Some(key), Some(invoice)) =
                    (key, object["latest_invoice"].as_str().or_else(|| object["latest_invoice"]["id"].as_str()))
                && super::stripe::get(key, &format!("invoices/{invoice}"), &[]).await?["status"] != "paid"
            {
                return Ok(Json(json!({ "ignored": "its first payment isn't in yet" })));
            }
            let change = match object["status"].as_str().unwrap_or_default() {
                "active" | "trialing" => Change::Plan {
                    plan: TEAM.id,
                    customer: text(&object["customer"]),
                    subscription: text(&object["id"]),
                    anchor: object["billing_cycle_anchor"].as_i64(),
                    ends: cancelling_until(object),
                },
                // Stripe is still retrying the payment: Team stays, with a notice.
                "past_due" => Change::Problem(PAYMENT_FAILED),
                // Retries are over: Free until it's paid. The subscription stays on the organization, so paying the open
                // invoice (Manage billing, which the plan page offers) brings Team back ("active" again).
                "unpaid" => Change::Plan {
                    plan: FREE.id,
                    customer: text(&object["customer"]),
                    subscription: text(&object["id"]),
                    anchor: None,
                    ends: None,
                },
                // Over for good (`incomplete_expired`'s invoice can't be paid): Free, and a new Checkout can start Team.
                "canceled" | "incomplete_expired" => {
                    Change::Plan { plan: FREE.id, customer: None, subscription: None, anchor: None, ends: None }
                }
                _ => Change::Nothing,
            };
            if !subscription_event(org_id, created, change).await? {
                return Ok(Json(json!({ "ignored": "an older event" })));
            }
            if object["status"] == "unpaid" {
                record_payment_problem(org_id, UNPAID).await?;
            }
        }
        "customer.subscription.deleted" => {
            let change = Change::Plan { plan: FREE.id, customer: None, subscription: None, anchor: None, ends: None };
            if !subscription_event(org_id, created, change).await? {
                return Ok(Json(json!({ "ignored": "an older event" })));
            }
        }
        "invoice.paid" => {
            // A subscription's first invoice paid after its subscription events were held back (a bank debit that
            // settled later, on a subscription Checkout didn't make): this is when it moves to Team.
            let subscription = object["subscription"]
                .as_str()
                .or_else(|| object["parent"]["subscription_details"]["subscription"].as_str());
            if plan != TEAM.id
                && let (Some(key), Some(id)) = (key, subscription)
                && matches!(which_subscription(org_id, Some(id)).await?, Which::Current)
            {
                let sub = super::stripe::get(key, &format!("subscriptions/{id}"), &[]).await?;
                if matches!(sub["status"].as_str(), Some("active" | "trialing")) {
                    let change = Change::Plan {
                        plan: TEAM.id,
                        customer: text(&sub["customer"]).or_else(|| text(&object["customer"])),
                        subscription: Some(id.to_string()),
                        anchor: sub["billing_cycle_anchor"].as_i64(),
                        ends: cancelling_until(&sub),
                    };
                    subscription_event(org_id, created, change).await?;
                }
            }
            if object["metadata"]["kind"] == "auto_reload"
                && let Some(invoice) = object["id"].as_str()
            {
                add_purchased_credits(org_id, CREDIT_PACK.credits, &format!("auto-reload: {invoice}")).await?;
            }
            // A paid invoice settles the problem it caused: its own failed payment, and a subscription's failed or
            // unpaid renewal when it's the subscription's invoice. A second subscription, a declined automatic pack or
            // a project that left the open source pool stays.
            let settled = json!(settled_by(object));
            db::query!(
                "UPDATE organizations SET billing_problem = NULL, updated_at = now() \
                 WHERE id = {org_id} AND billing_problem IN (SELECT jsonb_array_elements_text({settled}::jsonb))"
            )
            .update()
            .await?;
        }
        "invoice.payment_failed" => {
            // Stripe retries a delivery for days, so this can arrive after the invoice was paid (the card updated) or
            // voided (a declined automatic pack, whose reload records its own problem): only an invoice still unpaid
            // shows one, as Stripe says it is now.
            if let (Some(key), Some(id)) = (key, object["id"].as_str()) {
                let now = super::stripe::get(key, &format!("invoices/{id}"), &[]).await?;
                if !matches!(now["status"].as_str(), Some("open" | "uncollectible")) {
                    return Ok(Json(json!({ "ignored": "the invoice is no longer unpaid" })));
                }
            }
            // Stripe emails the failed payment itself; a declined automatic pack has its own email (the reload)
            record_payment_problem(org_id, &invoice_failed(object)).await?;
        }
        "charge.refunded" | "charge.dispute.created" | "charge.dispute.closed" => {
            let charge = disputed.as_ref().unwrap_or(object);
            let (Some(key), Some(charge_id)) = (key, charge["id"].as_str()) else {
                return Ok(Json(json!({ "ignored": "no Stripe key to trace the charge with" })));
            };
            use super::reversals::{self, Reversal};
            let reversal = match kind {
                // The amount refunded so far, in the charge's currency: turned into credits once the purchase is known.
                "charge.refunded" => Reversal::Refunded(charge["amount_refunded"].as_i64().unwrap_or(0)),
                "charge.dispute.created" => Reversal::Disputed,
                // Won, or an inquiry closed without a chargeback: the credits come back. Lost: they stay taken.
                _ if matches!(object["status"].as_str(), Some("won" | "warning_closed")) => Reversal::DisputeWon,
                _ => return Ok(Json(json!({ "ignored": "a lost dispute keeps the credits taken" }))),
            };
            let purchase = match reversals::reversed_purchase(org_id, charge_id).await? {
                Some(p) => Some(p),
                None => reversals::purchase_of(key, org_id, charge).await?,
            };
            let Some(purchase) = purchase else {
                return Ok(Json(json!({ "ignored": "the charge bought no credits" })));
            };
            let reversal = match reversal {
                Reversal::Refunded(refunded) => Reversal::Refunded(reversals::refunded_share(
                    purchase.credits,
                    charge["amount"].as_i64().unwrap_or(0),
                    refunded,
                )),
                other => other,
            };
            reversals::apply(org_id, charge_id, &purchase, reversal).await?;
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

/// When a subscription set to cancel ends: at the end of its period (`cancel_at_period_end`, with
/// `current_period_end` on the subscription or, in newer API versions, on its item), or at its `cancel_at`. `None` when
/// it isn't cancelling.
fn cancelling_until(subscription: &Value) -> Option<i64> {
    if subscription["cancel_at_period_end"].as_bool() == Some(true) {
        return subscription["current_period_end"]
            .as_i64()
            .or_else(|| subscription["items"]["data"][0]["current_period_end"].as_i64())
            .or_else(|| subscription["cancel_at"].as_i64());
    }
    subscription["cancel_at"].as_i64()
}

/// The problem a failed invoice shows ("Payment for VCI-0012 failed. …").
fn invoice_failed(invoice: &Value) -> String {
    let number = invoice["number"].as_str().unwrap_or("an invoice");
    format!("Payment for {number} failed. {INVOICE_FAILED_ADVICE}")
}

/// The end of every failed invoice's problem ([`invoice_failed`]): turning automatic packs back on clears it.
pub const INVOICE_FAILED_ADVICE: &str = "Update the card in Manage billing, then turn reloads back on.";

/// A declined automatic pack ([`super::reload`]): turning automatic packs back on clears it.
pub const AUTO_PACK_DECLINED: &str =
    "An automatic credit pack was declined. Update the card in Manage billing, then turn automatic packs back on.";

/// The problems a paid invoice settles: its own failed payment, and for a subscription's invoice, the subscription's
/// failed or unpaid renewal.
fn settled_by(invoice: &Value) -> Vec<String> {
    let mut settled = vec![invoice_failed(invoice)];
    let subscription =
        invoice["subscription"].as_str().or_else(|| invoice["parent"]["subscription_details"]["subscription"].as_str());
    if subscription.is_some() || invoice["billing_reason"].as_str().is_some_and(|r| r.starts_with("subscription")) {
        settled.extend([PAYMENT_FAILED.to_string(), UNPAID.to_string()]);
    }
    settled
}

const TWO_SUBSCRIPTIONS: &str = "This organization has two Team subscriptions. Cancel one in Manage billing.";
const PAYMENT_FAILED: &str = "The Team subscription's last payment failed. Update the card in Manage billing.";
const UNPAID: &str = "The Team subscription's payment failed and Stripe has stopped trying, so this organization is on \
                      Free. Pay the open invoice in Manage billing to go back to Team.";

/// What a subscription event does.
enum Change {
    /// Move to a plan, with the Stripe customer and subscription.
    Plan {
        plan: &'static str,
        customer: Option<String>,
        subscription: Option<String>,
        /// The subscription's `billing_cycle_anchor` (Unix seconds), when the event carries it: Team's credits renew
        /// on that day each month (sc-9388).
        anchor: Option<i64>,
        /// When a subscription set to cancel ends (Unix seconds): `None` clears it, as when a cancellation is undone.
        ends: Option<i64>,
    },
    /// Show a billing problem and pause automatic reloads.
    Problem(&'static str),
    Nothing,
}

/// Apply a subscription event created at `created` (Unix seconds) when it's newer than the last one applied: an older
/// one would undo a newer state (a late "active" after a cancellation). The check and the change happen in one
/// transaction with the organization's row locked, so two deliveries handled at once can't interleave. `false` when
/// it was older. A plan change emails the billing contact afterwards.
async fn subscription_event(org_id: i64, created: i64, change: Change) -> laravel::Result<bool> {
    let changed = db::transaction(async |tx| {
        let Some(row) = db::query!(
            tx,
            "SELECT plan, (stripe_event_at IS NULL OR stripe_event_at <= to_timestamp({created})) AS fresh \
             FROM organizations WHERE id = {org_id} FOR UPDATE"
        )
        .select_one()
        .await?
        else {
            return Ok(None);
        };
        if !row.try_get::<bool>("fresh")? {
            return Ok(None);
        }
        let before: String = row.try_get("plan")?;
        db::query!(tx, "UPDATE organizations SET stripe_event_at = to_timestamp({created}) WHERE id = {org_id}")
            .update()
            .await?;
        match &change {
            Change::Plan { plan, customer, subscription, anchor, ends } => {
                let plan: &str = plan;
                // Team's period (sc-9388): Stripe's billing anchor when the event has it; else the one already kept while
                // Team continues, or this event's time when the organization moves to Team (a checkout's subscription
                // starts then). Free keeps calendar months.
                db::query!(
                    tx,
                    "UPDATE organizations SET plan = {plan}, \
                       stripe_customer_id = COALESCE({customer}, stripe_customer_id), \
                       stripe_subscription_id = {subscription}, \
                       allowance_anchor = CASE WHEN {plan} = 'team' THEN COALESCE(to_timestamp({anchor}), \
                         CASE WHEN plan = 'team' THEN allowance_anchor END, to_timestamp({created})) END, \
                       team_ends_at = to_timestamp({ends}), updated_at = now() WHERE id = {org_id}"
                )
                .update()
                .await?;
            }
            Change::Problem(message) => {
                let message: &str = message;
                db::query!(
                    tx,
                    "UPDATE organizations SET billing_problem = {message}, reloads_paused_at = now(), \
                       updated_at = now() WHERE id = {org_id}"
                )
                .update()
                .await?;
            }
            Change::Nothing => {}
        }
        // The email is recorded with the change, so a change that commits always has it: queued after the commit, a
        // failure to queue lost it for good, since Stripe's retry finds the plan already changed (sc-9146).
        let mut emailed = 0;
        if let Change::Plan { plan, .. } = &change
            && before != *plan
        {
            let kind =
                Kind::PlanChanged { from: plan_by_id(&before).name.to_string(), to: plan_by_id(plan).name.to_string() };
            let dedupe = format!("plan_changed:{org_id}:{plan}:{created}");
            emailed = notify::queue_in(tx, &kind, To::Billing(org_id), None, &dedupe).await?;
        }
        Ok(Some(emailed))
    })
    .await?;
    let Some(emailed) = changed else { return Ok(false) };
    if emailed > 0
        && let Err(e) = notify::DeliverEmails.dispatch().await
    {
        // Recorded: the five-minute run sends it.
        tracing::warn!(org_id, error = %e, "couldn't queue the plan change email's delivery");
    }
    match change {
        Change::Plan { plan, .. } => {
            tracing::info!(org_id, plan, "plan changed");
        }
        Change::Problem(message) => tracing::warn!(org_id, message, "billing problem"),
        Change::Nothing => {}
    }
    Ok(true)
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
