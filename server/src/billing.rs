//! Paying for credits through Stripe: the Team subscription, credit packs bought on the billing page, and automatic
//! reloads, which buy a pack with the subscription's card when an organization on Team runs low (as CircleCI does).
//! Packs are prepaid: nothing is billed after the fact.

use loco_rs::prelude::*;

use crate::{
    models::organizations::{self, CREDIT_PACK, TEAM},
    settings::{Settings, StripeSettings},
};

/// Call Stripe's API. `Idempotency-Key` makes a retried charge return the first one instead of charging again.
///
/// # Errors
/// When Stripe can't be reached or refuses the request.
pub async fn stripe_request(
    stripe: &StripeSettings,
    method: reqwest::Method,
    path: &str,
    form: &[(&str, String)],
    idempotency_key: Option<&str>,
) -> Result<serde_json::Value> {
    let mut request = reqwest::Client::new()
        .request(method, format!("https://api.stripe.com/v1/{path}"))
        .basic_auth(&stripe.secret_key, Some(""));
    if !form.is_empty() {
        request = request.form(form);
    }
    if let Some(key) = idempotency_key {
        request = request.header("Idempotency-Key", key);
    }
    let response = request.send().await.map_err(|e| Error::string(&format!("Stripe: {e}")))?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.map_err(|e| Error::string(&format!("Stripe: {e}")))?;
    if !status.is_success() {
        return Err(Error::string(&format!("Stripe: HTTP {status}: {}", body["error"]["message"])));
    }
    Ok(body)
}

/// # Errors
/// When Stripe can't be reached or refuses the request.
pub async fn stripe_post(stripe: &StripeSettings, path: &str, form: &[(&str, String)]) -> Result<serde_json::Value> {
    stripe_request(stripe, reqwest::Method::POST, path, form, None).await
}

/// The card to charge for a reload: the subscription's, or else the customer's default.
async fn reload_card(stripe: &StripeSettings, org: &organizations::Model) -> Result<Option<String>> {
    let id = |v: &serde_json::Value| v.as_str().or_else(|| v["id"].as_str()).map(str::to_string);
    if let Some(sub) = &org.stripe_subscription_id {
        let s = stripe_request(stripe, reqwest::Method::GET, &format!("subscriptions/{sub}"), &[], None).await?;
        if let Some(card) = id(&s["default_payment_method"]) {
            return Ok(Some(card));
        }
    }
    let Some(customer) = &org.stripe_customer_id else { return Ok(None) };
    let c = stripe_request(stripe, reqwest::Method::GET, &format!("customers/{customer}"), &[], None).await?;
    Ok(id(&c["invoice_settings"]["default_payment_method"]))
}

/// Why an automatic reload didn't buy a pack.
#[derive(Debug, PartialEq, Eq)]
pub enum Reload {
    Bought,
    NotNeeded,
    /// Not on Team, payments not set up, or no card on file.
    Unavailable,
    /// This month's limit on automatic reloads is used up.
    LimitReached,
    /// Another reload is under way.
    InProgress,
    Declined(String),
}

/// Buy one pack with the card on file if an organization on Team has fewer than `CREDIT_PACK.reload_below` credits
/// left and its monthly limit on reloads allows another.
///
/// # Errors
/// On a database error, or when Stripe can't be reached.
pub async fn auto_reload(ctx: &AppContext, organization_id: i64) -> Result<Reload> {
    let db = &ctx.db;
    let settings = Settings::from_context(ctx)?;
    let org = organizations::Model::find_by_id(db, organization_id).await?;
    let Some(stripe) = settings.stripe.as_ref() else { return Ok(Reload::Unavailable) };
    if org.plan != TEAM.id || org.stripe_customer_id.is_none() {
        return Ok(Reload::Unavailable);
    }
    if org.credits_left(db).await? >= CREDIT_PACK.reload_below {
        return Ok(Reload::NotNeeded);
    }
    let reloads = org.reloads_this_month(db).await?;
    if reloads >= i64::from(org.auto_reload_packs) {
        return Ok(Reload::LimitReached);
    }
    // Claim the reload, so two builds finishing together buy one pack. A claim older than five minutes is stale.
    let claimed = db
        .execute_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "UPDATE organizations SET reload_started_at = now() WHERE id = $1 \
             AND (reload_started_at IS NULL OR reload_started_at < now() - interval '5 minutes')",
            [organization_id.into()],
        ))
        .await?
        .rows_affected()
        == 1;
    if !claimed {
        return Ok(Reload::InProgress);
    }
    let result = charge_pack(ctx, stripe, &org, reloads).await;
    db.execute_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DbBackend::Postgres,
        "UPDATE organizations SET reload_started_at = NULL WHERE id = $1",
        [organization_id.into()],
    ))
    .await?;
    let reload = result?;
    tracing::info!(organization_id, ?reload, "automatic reload");
    Ok(reload)
}

async fn charge_pack(
    ctx: &AppContext,
    stripe: &StripeSettings,
    org: &organizations::Model,
    reloads_so_far: i64,
) -> Result<Reload> {
    let Some(card) = reload_card(stripe, org).await? else { return Ok(Reload::Unavailable) };
    let customer = org.stripe_customer_id.clone().unwrap_or_default();
    let month = organizations::month_start().format("%Y-%m");
    let key = format!("visualci-reload-{}-{month}-{}", org.id, reloads_so_far + 1);
    let form = [
        ("amount", CREDIT_PACK.price_cents.to_string()),
        ("currency", "usd".to_string()),
        ("customer", customer),
        ("payment_method", card),
        ("off_session", "true".to_string()),
        ("confirm", "true".to_string()),
        ("description", format!("VisualCI credit pack: {} credits (automatic reload)", CREDIT_PACK.credits)),
        ("metadata[organization_id]", org.id.to_string()),
        ("metadata[kind]", "credit_pack".to_string()),
    ];
    let intent = match stripe_request(stripe, reqwest::Method::POST, "payment_intents", &form, Some(&key)).await {
        Ok(intent) => intent,
        // A declined card comes back as an HTTP error.
        Err(e) => return Ok(Reload::Declined(e.to_string())),
    };
    if intent["status"] != "succeeded" {
        return Ok(Reload::Declined(format!("payment {}", intent["status"])));
    }
    let reference = format!("auto-reload: {}", intent["id"].as_str().unwrap_or_default());
    organizations::Model::add_purchased_credits(&ctx.db, org.id, CREDIT_PACK.credits, &reference).await?;
    Ok(Reload::Bought)
}

/// Reload in the background of a build: a failure is logged, never fails the build.
pub async fn reload_quietly(ctx: &AppContext, organization_id: i64) {
    if let Err(e) = auto_reload(ctx, organization_id).await {
        tracing::warn!(organization_id, error = %e, "automatic reload failed");
    }
}
