//! Stripe's API, and the catalog billing uses, ported from today's server. Everything is a Stripe Product and Price,
//! created on first use: the products have fixed IDs, prices are found by lookup key (a changed amount gets a new
//! price, which takes the key), and the customer portal configuration is the one marked `metadata[visualci]`. Stripe
//! Tax is on everywhere, with billing addresses and tax IDs collected.

use laravel::db;
use laravel::http::client;
use serde_json::Value;
use tokio::sync::OnceCell;

use super::{CREDIT_PACK, TEAM};

/// Product tax code: Software as a service (SaaS), business use.
const TAX_CODE: &str = "txcd_10103001";
const TEAM_PRODUCT: &str = "visualci_team";
const PACK_PRODUCT: &str = "visualci_credit_pack";
const TEAM_PRICE: &str = "visualci_team_monthly";
const PACK_PRICE: &str = "visualci_credit_pack";
/// Marks the customer portal configuration this code manages.
const PORTAL_MARKER: &str = "visualci";

/// A Stripe API call: GET with a query, POST with a form, or DELETE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Delete,
}

/// Call Stripe's API. `idempotency_key` makes a retried request return the first result instead of acting again.
///
/// # Errors
/// When Stripe can't be reached or refuses the request.
pub async fn request(
    key: &str,
    method: Method,
    path: &str,
    form: &[(&str, String)],
    idempotency_key: Option<&str>,
) -> laravel::Result<Value> {
    let url = format!("https://api.stripe.com/v1/{path}");
    let pending = match method {
        Method::Get => client::get(url).query(form),
        Method::Post => client::post(url).form(form),
        Method::Delete => client::delete(url),
    };
    let mut pending = pending.basic_auth(key, "").accept_json();
    if let Some(k) = idempotency_key {
        pending = pending.header("Idempotency-Key", k);
    }
    let response = pending.await?;
    let body: Value = response.json().unwrap_or_default();
    if !response.successful() {
        return Err(laravel::Error::msg(format!("Stripe: HTTP {}: {}", response.status(), body["error"]["message"])));
    }
    Ok(body)
}

/// # Errors
/// When Stripe can't be reached or refuses the request.
pub async fn post(key: &str, path: &str, form: &[(&str, String)]) -> laravel::Result<Value> {
    request(key, Method::Post, path, form, None).await
}

/// # Errors
/// When Stripe can't be reached or refuses the request.
pub async fn get(key: &str, path: &str, query: &[(&str, String)]) -> laravel::Result<Value> {
    request(key, Method::Get, path, query, None).await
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
pub async fn catalog(key: &str) -> laravel::Result<&'static Catalog> {
    CATALOG.get_or_try_init(|| ensure_catalog(key)).await
}

/// Creates or updates the products, prices and portal configuration. Safe to run any number of times.
///
/// # Errors
/// When Stripe can't be reached or refuses a request.
pub async fn ensure_catalog(key: &str) -> laravel::Result<Catalog> {
    ensure_product(key, TEAM_PRODUCT, "VisualCI Team").await?;
    ensure_product(key, PACK_PRODUCT, &format!("VisualCI credit pack: {} credits", CREDIT_PACK.credits)).await?;
    let team_price = ensure_price(key, TEAM_PRICE, TEAM_PRODUCT, TEAM.price_cents, true).await?;
    let pack_price = ensure_price(key, PACK_PRICE, PACK_PRODUCT, CREDIT_PACK.price_cents, false).await?;
    let portal_configuration = ensure_portal(key, &team_price).await?;
    tracing::info!(team_price, pack_price, portal_configuration, "Stripe catalog ready");
    Ok(Catalog { team_price, pack_price, portal_configuration })
}

async fn ensure_product(key: &str, id: &str, name: &str) -> laravel::Result<()> {
    let form = [("name", name.to_string()), ("tax_code", TAX_CODE.to_string())];
    if get(key, &format!("products/{id}"), &[]).await.is_ok() {
        post(key, &format!("products/{id}"), &form).await?;
    } else {
        let mut create = vec![("id", id.to_string())];
        create.extend(form);
        post(key, "products", &create).await?;
    }
    Ok(())
}

async fn ensure_price(
    key: &str,
    lookup_key: &str,
    product: &str,
    cents: i64,
    monthly: bool,
) -> laravel::Result<String> {
    let found = get(key, "prices", &[("lookup_keys[]", lookup_key.to_string()), ("active", "true".into())]).await?;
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
    let price = post(key, "prices", &form).await?;
    price["id"].as_str().map(str::to_string).ok_or_else(|| laravel::Error::msg("Stripe: a price without an id"))
}

/// The customer portal: update the card, name, address and tax ID, see invoices, and cancel at the end of the period.
async fn ensure_portal(key: &str, team_price: &str) -> laravel::Result<String> {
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
        get(key, "billing_portal/configurations", &[("active", "true".into()), ("limit", "100".into())]).await?;
    let ours = existing["data"]
        .as_array()
        .and_then(|d| d.iter().find(|c| c["metadata"][PORTAL_MARKER].is_string()))
        .and_then(|c| c["id"].as_str().map(str::to_string));
    let config = match ours {
        Some(id) => post(key, &format!("billing_portal/configurations/{id}"), &form).await?,
        None => post(key, "billing_portal/configurations", &form).await?,
    };
    config["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| laravel::Error::msg("Stripe: a portal configuration without an id"))
}

/// The organization's Stripe customer, created (named after the organization, billed to `email`) the first time it
/// pays for anything.
///
/// # Errors
/// On a database error, or when Stripe can't be reached.
pub async fn ensure_customer(key: &str, org_id: i64, email: &str) -> laravel::Result<String> {
    let row = db::query!("SELECT name, slug, stripe_customer_id FROM organizations WHERE id = {org_id}")
        .select_one()
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    if let Some(id) = row.try_get::<Option<String>>("stripe_customer_id")? {
        return Ok(id);
    }
    let (name, slug): (String, String) = (row.try_get("name")?, row.try_get("slug")?);
    let form = [
        ("name", name),
        ("email", email.to_string()),
        ("metadata[organization_id]", org_id.to_string()),
        ("metadata[organization]", slug),
    ];
    let idempotency = format!("visualci-customer-{org_id}");
    let customer = request(key, Method::Post, "customers", &form, Some(&idempotency)).await?;
    let id = customer["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| laravel::Error::msg("Stripe: a customer without an id"))?;
    db::query!("UPDATE organizations SET stripe_customer_id = {id}, updated_at = now() WHERE id = {org_id}")
        .update()
        .await?;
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
