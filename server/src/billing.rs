//! Paying for credits through Stripe: the Team subscription, credit packs bought on the billing page, and automatic
//! reloads, which buy a pack with the card on file when an organization on Team runs low (as CircleCI does). Packs are
//! prepaid: nothing is billed after the fact.
//!
//! Everything is a Stripe Product and Price (`ensure_catalog`, created on first use and by `cargo loco task
//! stripe:setup`), and every payment has an invoice: subscriptions invoice themselves, pack Checkout creates one, and an
//! automatic reload is an invoice charged off-session. Stripe Tax is on everywhere (it adds tax only where VisualCI is
//! registered), with billing addresses and tax IDs collected.

use loco_rs::prelude::*;
use tokio::sync::OnceCell;

use crate::{
    models::{
        _entities::organizations as org_entity,
        organizations::{self, CREDIT_PACK, TEAM},
    },
    settings::{Settings, StripeSettings},
};

/// Product tax code: Software as a service (SaaS), business use.
const TAX_CODE: &str = "txcd_10103001";
const TEAM_PRODUCT: &str = "visualci_team";
const PACK_PRODUCT: &str = "visualci_credit_pack";
const TEAM_PRICE: &str = "visualci_team_monthly";
const PACK_PRICE: &str = "visualci_credit_pack";
/// Marks the customer portal configuration this code manages.
const PORTAL_MARKER: &str = "visualci";

/// Call Stripe's API. `Idempotency-Key` makes a retried request return the first result instead of acting again.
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
        .request(method.clone(), format!("https://api.stripe.com/v1/{path}"))
        .basic_auth(&stripe.secret_key, Some(""));
    if !form.is_empty() {
        request = if method == reqwest::Method::GET { request.query(form) } else { request.form(form) };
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

/// # Errors
/// When Stripe can't be reached or refuses the request.
pub async fn stripe_get(stripe: &StripeSettings, path: &str, query: &[(&str, String)]) -> Result<serde_json::Value> {
    stripe_request(stripe, reqwest::Method::GET, path, query, None).await
}

/// The Stripe objects billing uses, by ID.
#[derive(Clone, Debug)]
pub struct Catalog {
    pub team_price: String,
    pub pack_price: String,
    pub portal_configuration: String,
}

static CATALOG: OnceCell<Catalog> = OnceCell::const_new();

/// The catalog, created in Stripe the first time it's needed in this process.
///
/// # Errors
/// When Stripe can't be reached or refuses a request.
pub async fn catalog(stripe: &StripeSettings) -> Result<&'static Catalog> {
    CATALOG.get_or_try_init(|| ensure_catalog(stripe)).await
}

/// Creates or updates the products, prices and customer portal configuration. Safe to run any number of times: the
/// products have fixed IDs, prices are found by lookup key (a changed amount gets a new price, which takes the key),
/// and the portal configuration is the one marked with `metadata[visualci]`.
///
/// # Errors
/// When Stripe can't be reached or refuses a request.
pub async fn ensure_catalog(stripe: &StripeSettings) -> Result<Catalog> {
    ensure_product(stripe, TEAM_PRODUCT, "VisualCI Team").await?;
    ensure_product(stripe, PACK_PRODUCT, &format!("VisualCI credit pack: {} credits", CREDIT_PACK.credits)).await?;
    let team_price = ensure_price(stripe, TEAM_PRICE, TEAM_PRODUCT, TEAM.price_cents, true).await?;
    let pack_price = ensure_price(stripe, PACK_PRICE, PACK_PRODUCT, CREDIT_PACK.price_cents, false).await?;
    let portal_configuration = ensure_portal(stripe, &team_price).await?;
    tracing::info!(team_price, pack_price, portal_configuration, "Stripe catalog ready");
    Ok(Catalog { team_price, pack_price, portal_configuration })
}

async fn ensure_product(stripe: &StripeSettings, id: &str, name: &str) -> Result<()> {
    let form = [("name", name.to_string()), ("tax_code", TAX_CODE.to_string())];
    if stripe_get(stripe, &format!("products/{id}"), &[]).await.is_ok() {
        stripe_post(stripe, &format!("products/{id}"), &form).await?;
    } else {
        let mut create = vec![("id", id.to_string())];
        create.extend(form);
        stripe_post(stripe, "products", &create).await?;
    }
    Ok(())
}

async fn ensure_price(
    stripe: &StripeSettings,
    lookup_key: &str,
    product: &str,
    cents: i64,
    monthly: bool,
) -> Result<String> {
    let found =
        stripe_get(stripe, "prices", &[("lookup_keys[]", lookup_key.to_string()), ("active", "true".into())]).await?;
    if let Some(price) = found["data"].as_array().and_then(|d| d.first()) {
        let same = price["unit_amount"].as_i64() == Some(cents)
            && price["product"].as_str() == Some(product)
            && price["recurring"].is_object() == monthly;
        if same && let Some(id) = price["id"].as_str() {
            return Ok(id.to_string());
        }
    }
    let mut form = vec![
        ("product", product.to_string()),
        ("currency", "usd".to_string()),
        ("unit_amount", cents.to_string()),
        ("tax_behavior", "exclusive".to_string()),
        ("lookup_key", lookup_key.to_string()),
        ("transfer_lookup_key", "true".to_string()),
    ];
    if monthly {
        form.push(("recurring[interval]", "month".to_string()));
    }
    let price = stripe_post(stripe, "prices", &form).await?;
    price["id"].as_str().map(str::to_string).ok_or_else(|| Error::string("Stripe: a price without an id"))
}

/// The customer portal: update the card, name, address and tax ID, see invoices, and cancel at the end of the period.
async fn ensure_portal(stripe: &StripeSettings, team_price: &str) -> Result<String> {
    let form = vec![
        ("business_profile[headline]", "VisualCI billing".to_string()),
        ("features[customer_update][enabled]", "true".to_string()),
        ("features[customer_update][allowed_updates][]", "email".to_string()),
        ("features[customer_update][allowed_updates][]", "name".to_string()),
        ("features[customer_update][allowed_updates][]", "address".to_string()),
        ("features[customer_update][allowed_updates][]", "tax_id".to_string()),
        ("features[invoice_history][enabled]", "true".to_string()),
        ("features[payment_method_update][enabled]", "true".to_string()),
        ("features[subscription_cancel][enabled]", "true".to_string()),
        ("features[subscription_cancel][mode]", "at_period_end".to_string()),
        ("features[subscription_update][enabled]", "true".to_string()),
        ("features[subscription_update][default_allowed_updates][]", "price".to_string()),
        ("features[subscription_update][products][0][product]", TEAM_PRODUCT.to_string()),
        ("features[subscription_update][products][0][prices][]", team_price.to_string()),
        ("features[subscription_update][proration_behavior]", "create_prorations".to_string()),
        ("metadata[visualci]", "billing".to_string()),
    ];
    let existing =
        stripe_get(stripe, "billing_portal/configurations", &[("active", "true".into()), ("limit", "100".into())])
            .await?;
    let ours = existing["data"]
        .as_array()
        .and_then(|d| d.iter().find(|c| c["metadata"][PORTAL_MARKER].is_string()))
        .and_then(|c| c["id"].as_str().map(str::to_string));
    let config = match ours {
        Some(id) => stripe_post(stripe, &format!("billing_portal/configurations/{id}"), &form).await?,
        None => stripe_post(stripe, "billing_portal/configurations", &form).await?,
    };
    config["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| Error::string("Stripe: a portal configuration without an id"))
}

/// The organization's Stripe customer, created (named after the organization, billed to `email`) the first time it
/// pays for anything.
///
/// # Errors
/// On a database error, or when Stripe can't be reached.
pub async fn ensure_customer(
    ctx: &AppContext,
    stripe: &StripeSettings,
    org: &organizations::Model,
    email: &str,
) -> Result<String> {
    if let Some(id) = &org.stripe_customer_id {
        return Ok(id.clone());
    }
    let form = [
        ("name", org.name.clone()),
        ("email", email.to_string()),
        ("metadata[organization_id]", org.id.to_string()),
        ("metadata[organization]", org.slug.clone()),
    ];
    let key = format!("visualci-customer-{}", org.id);
    let customer = stripe_request(stripe, reqwest::Method::POST, "customers", &form, Some(&key)).await?;
    let id =
        customer["id"].as_str().map(str::to_string).ok_or_else(|| Error::string("Stripe: a customer without an id"))?;
    let mut a = org.clone().into_active_model();
    a.stripe_customer_id = Set(Some(id.clone()));
    a.update(&ctx.db).await?;
    Ok(id)
}

/// What every Checkout session sends for tax: Stripe Tax, the billing address, tax IDs, and both saved on the customer.
#[must_use]
pub fn checkout_tax_fields() -> Vec<(&'static str, String)> {
    vec![
        ("automatic_tax[enabled]", "true".to_string()),
        ("billing_address_collection", "required".to_string()),
        ("tax_id_collection[enabled]", "true".to_string()),
        ("customer_update[address]", "auto".to_string()),
        ("customer_update[name]", "auto".to_string()),
    ]
}

/// The card a reload charges: the subscription's (where Checkout saves it), or else the customer's default.
async fn reload_card(stripe: &StripeSettings, org: &organizations::Model) -> Result<Option<String>> {
    let id = |v: &serde_json::Value| v.as_str().or_else(|| v["id"].as_str()).map(str::to_string);
    if let Some(sub) = &org.stripe_subscription_id {
        let s = stripe_get(stripe, &format!("subscriptions/{sub}"), &[]).await?;
        if let Some(card) = id(&s["default_payment_method"]) {
            return Ok(Some(card));
        }
    }
    let Some(customer) = &org.stripe_customer_id else { return Ok(None) };
    let c = stripe_get(stripe, &format!("customers/{customer}"), &[]).await?;
    Ok(id(&c["invoice_settings"]["default_payment_method"]))
}

/// Why an automatic reload didn't buy a pack.
#[derive(Debug, PartialEq, Eq)]
pub enum Reload {
    Bought,
    NotNeeded,
    /// On a plan without packs (Free), payments not set up, or no card on file.
    Unavailable,
    /// This month's limit on automatic reloads is used up.
    LimitReached,
    /// A payment failed, and reloads wait until an owner fixes the card and turns them back on.
    Paused,
    /// Another reload is under way.
    InProgress,
    Declined(String),
}

/// Buy one pack with the card on file if an organization on a plan with packs (Team, open source) has fewer than `CREDIT_PACK.reload_below` credits
/// left and its monthly limit on reloads allows another.
///
/// # Errors
/// On a database error, or when Stripe can't be reached.
pub async fn auto_reload(ctx: &AppContext, organization_id: i64) -> Result<Reload> {
    let db = &ctx.db;
    let settings = Settings::from_context(ctx)?;
    let org = organizations::Model::find_by_id(db, organization_id).await?;
    let Some(stripe) = settings.stripe.as_ref() else { return Ok(Reload::Unavailable) };
    if !org.plan().credit_packs || org.stripe_customer_id.is_none() {
        return Ok(Reload::Unavailable);
    }
    if org.reloads_paused_at.is_some() {
        return Ok(Reload::Paused);
    }
    if org.credits_left(db).await? >= CREDIT_PACK.reload_below {
        return Ok(Reload::NotNeeded);
    }
    let reloads = org.reloads_this_month(db).await?;
    if reloads >= i64::from(org.auto_reload_packs) {
        // A limit of 0 means automatic packs are off: nothing to tell. Otherwise once a month.
        if org.auto_reload_packs > 0 {
            let kind = crate::notify::Kind::AutoBuyPaused(crate::notify::Paused::LimitReached(org.auto_reload_packs));
            let key = format!("auto_buy_limit:{}:{}", org.id, crate::notify::month_key());
            if let Err(e) = crate::notify::queue(ctx, &kind, crate::notify::To::Billing(&org), None, &key).await {
                tracing::warn!(org_id = org.id, error = %e, "auto-buy limit email");
            }
        }
        return Ok(Reload::LimitReached);
    }
    // Claim the reload, so two builds finishing together buy one pack. A claim older than five minutes is stale. The
    // claim's time names this attempt in Stripe's idempotency keys.
    let claim = db
        .query_one_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "UPDATE organizations SET reload_started_at = now() WHERE id = $1 \
             AND (reload_started_at IS NULL OR reload_started_at < now() - interval '5 minutes') \
             RETURNING (extract(epoch FROM reload_started_at) * 1000000)::BIGINT AS claimed",
            [organization_id.into()],
        ))
        .await?;
    let Some(claimed) = claim.map(|row| row.try_get::<i64>("", "claimed")).transpose()? else {
        return Ok(Reload::InProgress);
    };
    let result = charge_pack(ctx, stripe, &org, &format!("visualci-reload-{organization_id}-{claimed}")).await;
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

/// One pack as an invoice charged to the card on file: created, finalized and paid off-session, with Stripe Tax. A
/// declined card voids the invoice (so nothing retries it behind the organization's back), records the problem and
/// pauses reloads.
async fn charge_pack(
    ctx: &AppContext,
    stripe: &StripeSettings,
    org: &organizations::Model,
    key: &str,
) -> Result<Reload> {
    let catalog = catalog(stripe).await?;
    let Some(card) = reload_card(stripe, org).await? else { return Ok(Reload::Unavailable) };
    let customer = org.stripe_customer_id.clone().unwrap_or_default();
    let invoice = stripe_request(
        stripe,
        reqwest::Method::POST,
        "invoices",
        &[
            ("customer", customer.clone()),
            ("collection_method", "charge_automatically".to_string()),
            ("default_payment_method", card),
            ("auto_advance", "false".to_string()),
            ("automatic_tax[enabled]", "true".to_string()),
            ("pending_invoice_items_behavior", "exclude".to_string()),
            ("description", "Automatic reload: one credit pack".to_string()),
            ("metadata[organization_id]", org.id.to_string()),
            ("metadata[kind]", "auto_reload".to_string()),
        ],
        Some(&format!("{key}-invoice")),
    )
    .await?;
    let invoice_id = invoice["id"].as_str().unwrap_or_default().to_string();
    stripe_request(
        stripe,
        reqwest::Method::POST,
        "invoiceitems",
        &[
            ("customer", customer),
            ("invoice", invoice_id.clone()),
            ("pricing[price]", catalog.pack_price.clone()),
            ("quantity", "1".to_string()),
        ],
        Some(&format!("{key}-item")),
    )
    .await?;
    let finalized = stripe_request(
        stripe,
        reqwest::Method::POST,
        &format!("invoices/{invoice_id}/finalize"),
        &[("auto_advance", "false".to_string())],
        Some(&format!("{key}-finalize")),
    )
    .await?;
    if finalized["status"] == "paid" {
        // A zero total (a credit balance covered it) is paid on finalizing.
        return credit_reload(ctx, org, &invoice_id, finalized["hosted_invoice_url"].as_str()).await;
    }
    let paid = stripe_request(
        stripe,
        reqwest::Method::POST,
        &format!("invoices/{invoice_id}/pay"),
        &[("off_session", "true".to_string())],
        Some(&format!("{key}-pay")),
    )
    .await;
    match paid {
        Ok(invoice) if invoice["status"] == "paid" => {
            credit_reload(ctx, org, &invoice_id, invoice["hosted_invoice_url"].as_str()).await
        }
        // A declined card comes back as an HTTP error; anything short of paid is a failure too.
        other => {
            let reason = match other {
                Ok(invoice) => format!("the invoice is {}", invoice["status"]),
                Err(e) => e.to_string(),
            };
            if let Err(e) = stripe_post(stripe, &format!("invoices/{invoice_id}/void"), &[]).await {
                tracing::warn!(org_id = org.id, invoice_id, error = %e, "couldn't void a failed reload invoice");
            }
            record_payment_problem(
                ctx,
                org.id,
                "An automatic reload was declined. Update the card in Manage billing, then turn reloads back on.",
            )
            .await?;
            let kind = crate::notify::Kind::AutoBuyPaused(crate::notify::Paused::Declined(decline_reason(&reason)));
            let key = format!("auto_buy_declined:{}:{invoice_id}", org.id);
            if let Err(e) = crate::notify::queue(ctx, &kind, crate::notify::To::Billing(org), None, &key).await {
                tracing::warn!(org_id = org.id, error = %e, "declined pack email");
            }
            Ok(Reload::Declined(reason))
        }
    }
}

async fn credit_reload(
    ctx: &AppContext,
    org: &organizations::Model,
    invoice_id: &str,
    invoice_url: Option<&str>,
) -> Result<Reload> {
    let reference = format!("auto-reload: {invoice_id}");
    organizations::Model::add_purchased_credits(&ctx.db, org.id, CREDIT_PACK.credits, &reference).await?;
    let kind = crate::notify::Kind::PackBought {
        packs_this_month: org.reloads_this_month(&ctx.db).await?,
        limit: org.auto_reload_packs,
        invoice_url: invoice_url.map(str::to_string),
    };
    let key = format!("pack_bought:{}:{invoice_id}", org.id);
    if let Err(e) = crate::notify::queue(ctx, &kind, crate::notify::To::Billing(org), None, &key).await {
        tracing::warn!(org_id = org.id, error = %e, "pack bought email");
    }
    Ok(Reload::Bought)
}

/// Stripe's decline message from a failed payment's error, for the email.
fn decline_reason(error: &str) -> String {
    let reason = error.rsplit(": ").next().unwrap_or(error).trim().trim_end_matches('.');
    if reason.is_empty() { "no reason given".to_string() } else { reason.to_lowercase() }
}

/// A failed payment: the billing page shows `message`, and automatic reloads stop until an owner turns them back on.
///
/// # Errors
/// On a database error.
pub async fn record_payment_problem(ctx: &AppContext, org_id: i64, message: &str) -> Result<()> {
    let Some(org) = org_entity::Entity::find_by_id(org_id).one(&ctx.db).await? else { return Ok(()) };
    let mut a = org.into_active_model();
    a.billing_problem = Set(Some(message.to_string()));
    a.reloads_paused_at = Set(Some(chrono::Utc::now().into()));
    a.update(&ctx.db).await?;
    tracing::warn!(org_id, message, "billing problem");
    Ok(())
}

/// Reload in the background of a build: a failure is logged, never fails the build.
pub async fn reload_quietly(ctx: &AppContext, organization_id: i64) {
    if let Err(e) = auto_reload(ctx, organization_id).await {
        tracing::warn!(organization_id, error = %e, "automatic reload failed");
    }
}
