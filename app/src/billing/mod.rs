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

pub mod listeners;
pub mod reload;
pub mod reversals;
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
    /// Credits included each allowance period: a month from Team's billing day, or the calendar month (UTC) on Free
    /// (`domain::credits::period_at`).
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

/// Every organization on a self-hosted server (`VISUALCI_SELF_HOSTED`): unlimited, with no billing.
pub const SELF_HOSTED: Plan = Plan {
    id: "self_hosted",
    name: "Self-hosted",
    price_cents: 0,
    included_credits: 0,
    credit_packs: false,
    unlimited: true,
};

/// Whether this server is self-hosted (`config::SelfHosting`): no billing, every organization unlimited. False outside
/// the app's context.
#[must_use]
pub fn self_hosted() -> bool {
    laravel::context::Context::current().is_some()
        && laravel::config().get::<crate::config::SelfHosting>().is_some_and(|s| s.enabled)
}

/// At boot: `VISUALCI_SELF_HOSTED` is never set on VisualCI's own deployment, where it would make every customer
/// unlimited and turn billing off without a word. Any of `urls` (the app's addresses) on visualci.com refuses it.
///
/// # Errors
/// When the server is self-hosted and one of `urls` is visualci.com or a host under it.
pub fn check_self_hosted(self_hosted: bool, urls: &[&str]) -> laravel::Result<()> {
    if !self_hosted {
        return Ok(());
    }
    for url in urls {
        let host = url.split("://").nth(1).unwrap_or(url).split(['/', ':']).next().unwrap_or_default();
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if host == "visualci.com" || host.ends_with(".visualci.com") {
            return Err(laravel::Error::msg(format!(
                "VISUALCI_SELF_HOSTED is set on visualci.com's own deployment ({url}): every organization would be \
                 unlimited and billing off. Unset it."
            )));
        }
    }
    Ok(())
}

/// The plans anyone can choose (Staff isn't one of them).
pub const PLANS: &[Plan] = &[FREE, TEAM];

/// The plan with this id (an organization's `plan` column). Anything unknown is Free. On a self-hosted server, every
/// organization's is [`SELF_HOSTED`], whatever the column says.
#[must_use]
pub fn plan_by_id(id: &str) -> Plan {
    if self_hosted() {
        return SELF_HOSTED;
    }
    [TEAM, STAFF].into_iter().find(|p| p.id == id).unwrap_or(FREE)
}

use crate::config::Stripe;

impl Stripe {
    /// Whether the secret key is a live one (`sk_live_`, `rk_live_`); `None` without a key.
    #[must_use]
    pub fn live(&self) -> Option<bool> {
        let key = self.secret_key.as_deref().map(str::trim).filter(|k| !k.is_empty())?;
        Some(key.starts_with("sk_live_") || key.starts_with("rk_live_"))
    }
}

/// At boot: production never runs on a test key (`sk_test_`, `rk_test_`), which would take no real payments while
/// granting real plans and credits. (Production can't start without the key and the webhook secret at all:
/// `config::Stripe`.)
///
/// # Errors
/// In production, when the key isn't a live one.
pub fn check(stripe: &Stripe, production: bool, self_hosted: bool) -> laravel::Result<()> {
    if production && !self_hosted && stripe.live() == Some(false) {
        return Err(laravel::Error::msg(
            "VISUALCI_STRIPE_SECRET_KEY is a test key; production needs a live one (sk_live_ or rk_live_)",
        ));
    }
    Ok(())
}
