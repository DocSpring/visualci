//! Billing: the plans and the credit pack (the catalogue), Stripe's settings, and its routes and webhook. The credit
//! ledger (balances, spending, usage) is `domain::credits`.

/// A prepaid credit pack, used after the month's allowance. Pack credits don't expire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CreditPack {
    pub credits: i64,
    pub price_cents: i64,
    /// An automatic reload buys a pack when the credits left (allowance and packs) fall below this.
    pub reload_below: i64,
}

/// Most automatic reloads an organization can allow in a month.
pub const MAX_AUTO_RELOAD_PACKS: i32 = 50;

/// One pack: 500,000 credits for $15, as today.
pub const CREDIT_PACK: CreditPack = CreditPack { credits: 500_000, price_cents: 1_500, reload_below: 100_000 };

pub mod routes;
pub mod stripe;
pub mod webhook;

/// A plan. Builds use credits: 1 per snapshot checked, 5 per text diff, 10 per image diff and 20 per PDF page drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Plan {
    pub id: &'static str,
    pub name: &'static str,
    /// US cents per month.
    pub price_cents: i64,
    /// Credits included each calendar month (UTC).
    pub included_credits: i64,
    /// Whether the organization can buy credit packs for builds past the allowance. Without them, builds stop until
    /// the month renews.
    pub credit_packs: bool,
    /// No allowance or limit at all: builds never stop for credits. Usage is still recorded.
    pub unlimited: bool,
}

pub const FREE: Plan =
    Plan { id: "free", name: "Free", price_cents: 0, included_credits: 25_000, credit_packs: false, unlimited: false };
pub const TEAM: Plan = Plan {
    id: "team",
    name: "Team",
    price_cents: 2_900,
    included_credits: 1_000_000,
    credit_packs: true,
    unlimited: false,
};
/// DocSpring's own organizations: unlimited, free, and never offered.
pub const STAFF: Plan =
    Plan { id: "staff", name: "Staff", price_cents: 0, included_credits: 0, credit_packs: false, unlimited: true };

/// The plans anyone can choose (Staff isn't one of them).
pub const PLANS: &[Plan] = &[FREE, TEAM];

/// The plan with this id (an organization's `plan` column). Anything unknown is Free.
#[must_use]
pub fn plan_by_id(id: &str) -> Plan {
    [TEAM, STAFF].into_iter().find(|p| p.id == id).unwrap_or(FREE)
}

/// Stripe (`STRIPE_SECRET_KEY`, `STRIPE_WEBHOOK_SECRET`). Production's keys come only from the cluster's
/// ExternalSecrets; tests fake Stripe.
#[derive(Clone, laravel::config::Section)]
pub struct Stripe {
    #[env("STRIPE_SECRET_KEY")]
    pub secret_key: Option<String>,
    #[env("STRIPE_WEBHOOK_SECRET")]
    pub webhook_secret: Option<String>,
}

impl Stripe {
    /// Whether the secret key is a live one (`sk_live_`, `rk_live_`); `None` without a key.
    #[must_use]
    pub fn live(&self) -> Option<bool> {
        let key = self.secret_key.as_deref().map(str::trim).filter(|k| !k.is_empty())?;
        Some(key.starts_with("sk_live_") || key.starts_with("rk_live_"))
    }
}

/// At boot: production needs Stripe's key and webhook secret, and never runs on a test key (`sk_test_`, `rk_test_`),
/// which would take no real payments while granting real plans and credits.
///
/// # Errors
/// In production, when either is missing or the key isn't a live one.
pub fn check(stripe: &Stripe, production: bool) -> laravel::Result<()> {
    if !production {
        return Ok(());
    }
    let set = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
    let missing: Vec<&str> =
        [("STRIPE_SECRET_KEY", &stripe.secret_key), ("STRIPE_WEBHOOK_SECRET", &stripe.webhook_secret)]
            .into_iter()
            .filter(|(_, v)| !set(v))
            .map(|(name, _)| name)
            .collect();
    if !missing.is_empty() {
        return Err(laravel::Error::msg(format!(
            "Stripe isn't configured: {} not set. Production needs both: without them nobody can pay, and Stripe's \
             events (payments, subscriptions) are refused.",
            missing.join(", ")
        )));
    }
    if stripe.live() == Some(false) {
        return Err(laravel::Error::msg(
            "STRIPE_SECRET_KEY is a test key; production needs a live one (sk_live_ or rk_live_)",
        ));
    }
    Ok(())
}
