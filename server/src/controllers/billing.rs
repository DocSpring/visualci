//! Plans and credit packs. Free has an allowance each month, then builds stop until the month renews. Team is a
//! monthly subscription through Stripe Checkout with a larger allowance; past it, builds use prepaid credit packs,
//! bought here or reloaded automatically with the subscription's card (`crate::billing`), up to a monthly limit an
//! owner or admin sets. Choosing a plan, buying packs and the limit stay with people: the MCP server has none of them.

use hmac::{Hmac, Mac};
use loco_rs::prelude::*;
use serde::Deserialize;
use sha2::Sha256;

use super::session::CurrentUser;
use crate::{
    billing::{self, catalog, checkout_tax_fields, ensure_customer, stripe_get, stripe_post, stripe_request},
    models::{
        _entities::organizations as org_entity,
        organizations::{self, CREDIT_PACK, MAX_AUTO_RELOAD_PACKS, PLANS, TEAM},
    },
    settings::Settings,
};

#[debug_handler]
async fn plans(State(ctx): State<AppContext>) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    format::json(serde_json::json!({
        "plans": PLANS,
        "credit_pack": CREDIT_PACK,
        "max_auto_reload_packs": MAX_AUTO_RELOAD_PACKS,
        "stripe_enabled": settings.stripe.is_some(),
    }))
}

/// The organization, if the user is one of its admins (they choose the plan and pay).
async fn billing_org(ctx: &AppContext, user_id: i64, slug: &str) -> Result<organizations::Model> {
    let org = organizations::Model::find_by_slug(&ctx.db, slug).await.map_err(|_| Error::NotFound)?;
    match org.role_of(&ctx.db, user_id).await? {
        Some(crate::models::memberships::Role::Admin) => Ok(org),
        Some(_) => Err(Error::Unauthorized("only admins can change the plan".into())),
        None => Err(Error::NotFound),
    }
}

/// The organization's Stripe customer and Stripe settings, for the payment-method and invoice endpoints (admins only).
async fn billing_customer(
    ctx: &AppContext,
    user_id: i64,
    slug: &str,
) -> Result<(organizations::Model, Option<String>, crate::settings::StripeSettings)> {
    let settings = Settings::from_context(ctx)?;
    let stripe = settings.stripe.clone().ok_or_else(|| Error::BadRequest("payments aren't set up yet".into()))?;
    let org = billing_org(ctx, user_id, slug).await?;
    let customer = org.stripe_customer_id.clone();
    Ok((org, customer, stripe))
}

/// The customer's default payment method (its id), as invoices use it.
async fn default_method(stripe: &crate::settings::StripeSettings, customer: &str) -> Result<Option<String>> {
    let c = stripe_get(stripe, &format!("customers/{customer}"), &[]).await?;
    let d = &c["invoice_settings"]["default_payment_method"];
    Ok(d.as_str().map(str::to_string).or_else(|| d["id"].as_str().map(str::to_string)))
}

/// A payment method, checked to be this customer's before anything is done with it.
async fn own_method(stripe: &crate::settings::StripeSettings, customer: &str, id: &str) -> Result<serde_json::Value> {
    if !id.starts_with("pm_") && !id.starts_with("card_") && !id.starts_with("src_") {
        return Err(Error::NotFound);
    }
    let pm = stripe_get(stripe, &format!("payment_methods/{id}"), &[]).await.map_err(|_| Error::NotFound)?;
    if pm["customer"].as_str() != Some(customer) {
        return Err(Error::NotFound);
    }
    Ok(pm)
}

/// The organization's saved payment methods: cards (brand, last 4, expiry) and others by type, the default marked.
#[debug_handler]
async fn payment_methods(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
) -> Result<Response> {
    let (_, customer, stripe) = billing_customer(&ctx, user.id, &org).await?;
    let Some(customer) = customer else { return format::json(serde_json::json!({ "methods": [] })) };
    let mut default = default_method(&stripe, &customer).await?;
    let list =
        stripe_get(&stripe, &format!("customers/{customer}/payment_methods"), &[("limit", "100".into())]).await?;
    // A first card (just added in Checkout's setup mode) becomes the default, so invoices and reloads can use it.
    if default.is_none()
        && let Some(newest) = list["data"][0]["id"].as_str()
    {
        stripe_post(
            &stripe,
            &format!("customers/{customer}"),
            &[("invoice_settings[default_payment_method]", newest.to_string())],
        )
        .await?;
        default = Some(newest.to_string());
    }
    let methods: Vec<serde_json::Value> = list["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let kind = m["type"].as_str().unwrap_or("");
            let card = &m["card"];
            serde_json::json!({
                "id": m["id"],
                "type": kind,
                "brand": card["brand"],
                "last4": card["last4"].as_str().or_else(|| m[kind]["last4"].as_str()),
                "exp_month": card["exp_month"],
                "exp_year": card["exp_year"],
                "default": m["id"].as_str() == default.as_deref(),
            })
        })
        .collect();
    format::json(serde_json::json!({ "methods": methods }))
}

/// "Add payment method": Stripe Checkout in setup mode, back to the Payment methods tab. The new method becomes the
/// default when there wasn't one (the next listing sets it).
#[debug_handler]
async fn add_payment_method(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let (org, _, stripe) = billing_customer(&ctx, user.id, &org).await?;
    let customer = ensure_customer(&ctx, &stripe, &org, &user.email).await?;
    let back = format!("{}/{}/billing/payment-methods", settings.app_url(), org.slug);
    let form = [
        ("mode", "setup".to_string()),
        ("customer", customer),
        ("currency", "usd".to_string()),
        ("success_url", format!("{back}?added=1")),
        ("cancel_url", back),
        ("metadata[organization_id]", org.id.to_string()),
    ];
    let session = stripe_post(&stripe, "checkout/sessions", &form).await?;
    format::json(serde_json::json!({ "url": session["url"] }))
}

/// "Make default": invoices and automatic reloads charge it from now on.
#[debug_handler]
async fn default_payment_method(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, id)): Path<(String, String)>,
) -> Result<Response> {
    let (org, customer, stripe) = billing_customer(&ctx, user.id, &org).await?;
    let customer = customer.ok_or(Error::NotFound)?;
    own_method(&stripe, &customer, &id).await?;
    stripe_post(&stripe, &format!("customers/{customer}"), &[("invoice_settings[default_payment_method]", id.clone())])
        .await?;
    // The subscription charges its own default when it has one: keep them the same.
    if let Some(sub) = &org.stripe_subscription_id {
        stripe_post(&stripe, &format!("subscriptions/{sub}"), &[("default_payment_method", id)]).await?;
    }
    format::json(serde_json::json!({ "ok": true }))
}

/// "Remove": detach a payment method. The default can't go while a paid plan needs it.
#[debug_handler]
async fn remove_payment_method(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, id)): Path<(String, String)>,
) -> Result<Response> {
    let (org, customer, stripe) = billing_customer(&ctx, user.id, &org).await?;
    let customer = customer.ok_or(Error::NotFound)?;
    own_method(&stripe, &customer, &id).await?;
    if org.stripe_subscription_id.is_some() && default_method(&stripe, &customer).await?.as_deref() == Some(id.as_str())
    {
        return Err(Error::BadRequest("make another card the default first: the Team plan charges this one".into()));
    }
    stripe_request(&stripe, reqwest::Method::POST, &format!("payment_methods/{id}/detach"), &[], None).await?;
    format::json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct InvoicesQuery {
    /// Stripe's cursor: the last invoice id of the previous page.
    #[serde(default)]
    after: Option<String>,
}

/// The organization's Stripe invoices, newest first, 20 at a time, with their PDFs and hosted pages.
#[debug_handler]
async fn invoices(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Query(q): Query<InvoicesQuery>,
) -> Result<Response> {
    let (_, customer, stripe) = billing_customer(&ctx, user.id, &org).await?;
    let Some(customer) = customer else {
        return format::json(serde_json::json!({ "invoices": [], "has_more": false }));
    };
    let mut query = vec![("customer", customer), ("limit", "20".to_string())];
    if let Some(after) = q.after.filter(|a| a.starts_with("in_")) {
        query.push(("starting_after", after));
    }
    let list = stripe_get(&stripe, "invoices", &query).await?;
    let invoices: Vec<serde_json::Value> = list["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["status"].as_str() != Some("draft"))
        .map(|i| {
            let description = i["lines"]["data"][0]["description"].as_str().or_else(|| i["description"].as_str());
            serde_json::json!({
                "id": i["id"], "number": i["number"], "created": i["created"], "description": description,
                "total": i["total"], "currency": i["currency"], "status": i["status"],
                "pdf": i["invoice_pdf"], "url": i["hosted_invoice_url"],
            })
        })
        .collect();
    format::json(serde_json::json!({ "invoices": invoices, "has_more": list["has_more"] }))
}

#[derive(Deserialize)]
struct CheckoutParams {
    plan: String,
}

/// Stripe Checkout for the Team subscription (the Team Price, flexible billing mode, Stripe Tax).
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
    if org.plan == TEAM.id || org.stripe_subscription_id.is_some() {
        return bad_request("this organization already has a Team subscription");
    }
    if org.plan().unlimited {
        return bad_request("this organization is on the Staff plan, which has no limits");
    }
    let catalog = catalog(stripe).await?;
    let customer = ensure_customer(&ctx, stripe, &org, &user.email).await?;
    let base = format!("{}/{}/billing", settings.app_url(), org.slug);
    let mut form = vec![
        ("mode", "subscription".to_string()),
        ("customer", customer),
        ("success_url", format!("{base}?checkout=success")),
        ("cancel_url", format!("{base}?checkout=cancelled")),
        ("client_reference_id", org.id.to_string()),
        ("line_items[0][price]", catalog.team_price.clone()),
        ("line_items[0][quantity]", "1".to_string()),
        ("metadata[organization_id]", org.id.to_string()),
        ("subscription_data[metadata][organization_id]", org.id.to_string()),
        ("subscription_data[billing_mode][type]", "flexible".to_string()),
    ];
    form.extend(checkout_tax_fields());
    let body = stripe_post(stripe, "checkout/sessions", &form).await?;
    format::json(serde_json::json!({ "url": body["url"] }))
}

#[derive(Deserialize)]
struct PackParams {
    #[serde(default = "one")]
    packs: i64,
}

const fn one() -> i64 {
    1
}

/// Stripe Checkout for credit packs (one-off payment, with an invoice and Stripe Tax), on Team.
#[debug_handler]
async fn buy_packs(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Json(p): Json<PackParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let Some(stripe) = settings.stripe.as_ref() else {
        return bad_request("payments aren't set up yet");
    };
    if !(1..=20).contains(&p.packs) {
        return bad_request("buy between 1 and 20 packs at a time");
    }
    let org = billing_org(&ctx, user.id, &org).await?;
    let Some(customer) = org.stripe_customer_id.clone().filter(|_| org.plan().credit_packs) else {
        return bad_request("credit packs come with the Team plan");
    };
    let catalog = catalog(stripe).await?;
    let base = format!("{}/{}/billing", settings.app_url(), org.slug);
    let mut form = vec![
        ("mode", "payment".to_string()),
        ("customer", customer),
        ("success_url", format!("{base}?packs=success")),
        ("cancel_url", format!("{base}?packs=cancelled")),
        ("client_reference_id", org.id.to_string()),
        ("line_items[0][price]", catalog.pack_price.clone()),
        ("line_items[0][quantity]", p.packs.to_string()),
        ("invoice_creation[enabled]", "true".to_string()),
        ("metadata[organization_id]", org.id.to_string()),
        ("metadata[kind]", "credit_pack".to_string()),
        ("metadata[packs]", p.packs.to_string()),
    ];
    form.extend(checkout_tax_fields());
    let body = stripe_post(stripe, "checkout/sessions", &form).await?;
    format::json(serde_json::json!({ "url": body["url"] }))
}

#[derive(Deserialize)]
struct AutoReloadParams {
    packs: i32,
}

/// How many packs automatic reloads may buy in a month (0 turns them off). Setting it also resumes reloads that a
/// failed payment paused: the owner says the card is fixed.
#[debug_handler]
async fn set_auto_reload(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Json(p): Json<AutoReloadParams>,
) -> Result<Response> {
    if !(0..=MAX_AUTO_RELOAD_PACKS).contains(&p.packs) {
        return bad_request(format!("automatic reloads can buy 0 to {MAX_AUTO_RELOAD_PACKS} packs a month"));
    }
    let org = billing_org(&ctx, user.id, &org).await?;
    let mut a = org.into_active_model();
    a.auto_reload_packs = Set(p.packs);
    a.reloads_paused_at = Set(None);
    a.billing_problem = Set(None);
    let org = a.update(&ctx.db).await?;
    format::json(serde_json::json!({ "usage": org.usage(&ctx.db).await? }))
}

/// Stripe's customer portal: change the card, name, address and tax ID, see invoices, cancel at the end of the period.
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
    let catalog = catalog(stripe).await?;
    let form = [
        ("customer", customer),
        ("configuration", catalog.portal_configuration.clone()),
        ("return_url", format!("{}/{}/billing", settings.app_url(), org.slug)),
    ];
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
    let before = org.plan().name;
    let changed = org.plan != plan;
    let mut a = org.into_active_model();
    a.plan = Set(plan.to_string());
    if customer.is_some() {
        a.stripe_customer_id = Set(customer);
    }
    a.stripe_subscription_id = Set(subscription);
    let org = a.update(&ctx.db).await?;
    tracing::info!(org_id, plan, "plan changed");
    if changed {
        let kind = crate::notify::Kind::PlanChanged { from: before.to_string(), to: org.plan().name.to_string() };
        let key = format!("plan_changed:{org_id}:{plan}:{}", chrono::Utc::now().timestamp());
        crate::notify::queue(ctx, &kind, crate::notify::To::Billing(&org), None, &key).await?;
    }
    Ok(())
}

/// The organization a Stripe object belongs to: its `metadata[organization_id]`, else its customer's organization.
async fn org_for(ctx: &AppContext, object: &serde_json::Value) -> Result<Option<i64>> {
    if let Some(id) = object["metadata"]["organization_id"].as_str().and_then(|s| s.parse().ok()) {
        return Ok(Some(id));
    }
    let customer = object["customer"].as_str().or_else(|| object["customer"]["id"].as_str());
    let Some(customer) = customer else { return Ok(None) };
    Ok(org_entity::Entity::find()
        .filter(org_entity::Column::StripeCustomerId.eq(customer))
        .one(&ctx.db)
        .await?
        .map(|o| o.id))
}

/// Whether a subscription event created at `created` (Unix seconds) is newer than the last one applied to the
/// organization, recording it if so. Stripe sends events in any order and retries them for days: an older one would
/// undo a newer state (a late "active" after a cancellation).
async fn fresh_subscription_event(ctx: &AppContext, org_id: i64, created: i64) -> Result<bool> {
    let row = ctx
        .db
        .query_one_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "UPDATE organizations SET stripe_event_at = to_timestamp($1) \
             WHERE id = $2 AND (stripe_event_at IS NULL OR stripe_event_at <= to_timestamp($1)) RETURNING id",
            [created.into(), org_id.into()],
        ))
        .await?;
    Ok(row.is_some())
}

/// What an event about subscription `id` may do to the organization: `Current` when it's the organization's
/// subscription (or it has none), `Other` when the organization pays through another one.
enum Which {
    Current,
    Other,
}

async fn which_subscription(ctx: &AppContext, org_id: i64, id: Option<&str>) -> Result<Which> {
    let org = org_entity::Entity::find_by_id(org_id).one(&ctx.db).await?;
    Ok(match org.and_then(|o| o.stripe_subscription_id) {
        Some(current) if Some(current.as_str()) != id => Which::Other,
        _ => Which::Current,
    })
}

async fn clear_problem(ctx: &AppContext, org_id: i64) -> Result<()> {
    if let Some(org) = org_entity::Entity::find_by_id(org_id).one(&ctx.db).await?
        && org.billing_problem.is_some()
    {
        let mut a = org.into_active_model();
        a.billing_problem = Set(None);
        a.update(&ctx.db).await?;
    }
    Ok(())
}

/// Stripe's webhook. Every event is safe to receive twice.
///
/// - `checkout.session.completed`: a subscription moves the organization to Team; a paid pack adds its credits.
/// - `customer.subscription.updated`: active keeps it on Team; past due or unpaid shows a billing problem.
/// - `customer.subscription.deleted`: back to Free.
/// - `invoice.paid`: an automatic reload's credits (if the reload itself didn't record them), and any billing problem
///   is over.
/// - `invoice.payment_failed`: shows the problem and pauses automatic reloads.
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
    let text = |v: &serde_json::Value| v.as_str().map(str::to_string);
    let kind = event["type"].as_str().unwrap_or_default();
    let Some(org_id) = org_for(&ctx, object).await? else {
        return format::json(serde_json::json!({ "ignored": "not a VisualCI organization's" }));
    };
    let created = event["created"].as_i64().unwrap_or_default();
    match kind {
        "checkout.session.completed" if object["mode"] == "subscription" => {
            let subscription = text(&object["subscription"]);
            match which_subscription(&ctx, org_id, subscription.as_deref()).await? {
                // A second checkout finished while the first is active (two tabs): keep the first, and say so.
                Which::Other => {
                    billing::record_payment_problem(
                        &ctx,
                        org_id,
                        "This organization has two Team subscriptions. Cancel one in Manage billing.",
                    )
                    .await?;
                }
                Which::Current if fresh_subscription_event(&ctx, org_id, created).await? => {
                    set_plan(&ctx, org_id, TEAM.id, text(&object["customer"]), subscription).await?;
                }
                Which::Current => {}
            }
        }
        "checkout.session.completed" if object["mode"] == "payment" && object["metadata"]["kind"] == "credit_pack" => {
            let packs: i64 = object["metadata"]["packs"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
            if packs == 0 {
                return bad_request("session without VisualCI metadata");
            }
            if object["payment_status"] != "paid" {
                return format::json(serde_json::json!({ "ignored": "not paid" }));
            }
            let reference = format!("packs: {}", object["id"].as_str().unwrap_or_default());
            organizations::Model::add_purchased_credits(&ctx.db, org_id, packs * CREDIT_PACK.credits, &reference)
                .await?;
        }
        // Only the organization's own subscription, and only events newer than the last one applied.
        "customer.subscription.updated" | "customer.subscription.deleted"
            if matches!(which_subscription(&ctx, org_id, object["id"].as_str()).await?, Which::Other)
                || !fresh_subscription_event(&ctx, org_id, created).await? =>
        {
            return format::json(serde_json::json!({ "ignored": "another subscription, or an older event" }));
        }
        "customer.subscription.updated" => match object["status"].as_str().unwrap_or_default() {
            "active" | "trialing" => {
                set_plan(&ctx, org_id, TEAM.id, text(&object["customer"]), text(&object["id"])).await?;
            }
            "past_due" | "unpaid" => {
                billing::record_payment_problem(
                    &ctx,
                    org_id,
                    "The Team subscription's last payment failed. Update the card in Manage billing.",
                )
                .await?;
            }
            _ => {}
        },
        "customer.subscription.deleted" => {
            set_plan(&ctx, org_id, organizations::FREE.id, None, None).await?;
        }
        "invoice.paid" => {
            if object["metadata"]["kind"] == "auto_reload"
                && let Some(invoice) = object["id"].as_str()
            {
                let reference = format!("auto-reload: {invoice}");
                organizations::Model::add_purchased_credits(&ctx.db, org_id, CREDIT_PACK.credits, &reference).await?;
            }
            clear_problem(&ctx, org_id).await?;
        }
        "invoice.payment_failed" => {
            let number = object["number"].as_str().unwrap_or("an invoice");
            billing::record_payment_problem(
                &ctx,
                org_id,
                &format!("Payment for {number} failed. Update the card in Manage billing, then turn reloads back on."),
            )
            .await?;
            // The email comes from Stripe ("Send emails when card payments fail", sc-8417), so there's no second one;
            // a declined automatic pack has its own (`billing::charge_pack`), since that invoice is voided.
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
        .add("/api/ui/orgs/{org}/billing/packs", post(buy_packs))
        .add("/api/ui/orgs/{org}/billing/auto-reload", put(set_auto_reload))
        .add("/api/ui/orgs/{org}/billing/payment-methods", get(payment_methods))
        .add("/api/ui/orgs/{org}/billing/payment-methods/setup", post(add_payment_method))
        .add("/api/ui/orgs/{org}/billing/payment-methods/{id}/default", post(default_payment_method))
        .add("/api/ui/orgs/{org}/billing/payment-methods/{id}", delete(remove_payment_method))
        .add("/api/ui/orgs/{org}/billing/invoices", get(invoices))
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
