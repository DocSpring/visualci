//! Billing (sc-8900, the billing side; ported from today's server as it moves over). For now, the credit pack the
//! emails quote.

/// A pack of credits bought on top of a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreditPack {
    pub credits: i64,
    pub price_cents: i64,
    /// Automatic packs buy one when the balance falls below this.
    pub reload_below: i64,
}

/// Most automatic reloads an organization can allow in a month.
pub const MAX_AUTO_RELOAD_PACKS: i32 = 50;

/// One pack: 500,000 credits for $15, as today.
pub const CREDIT_PACK: CreditPack = CreditPack { credits: 500_000, price_cents: 1_500, reload_below: 100_000 };

pub mod routes;
pub mod stripe;
pub mod webhook;

/// A plan an organization can be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub id: &'static str,
    pub name: &'static str,
    /// US cents per month.
    pub price_cents: i64,
    /// Credits included each calendar month (UTC).
    pub included_credits: i64,
    /// Whether the organization can buy credit packs past the allowance.
    pub credit_packs: bool,
    /// No allowance or limit at all: builds never stop for credits.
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

/// Add purchased credits once per `reference` (a Checkout session or an invoice): `true` when added, `false` when
/// that reference was already credited. Two callers that both get here (an automatic reload and its `invoice.paid`
/// webhook) are kept apart by the `credit_transactions_purchase_once` index.
///
/// # Errors
/// On a database error.
pub async fn add_purchased_credits(org_id: i64, credits: i64, reference: &str) -> laravel::Result<bool> {
    let added = laravel::db::transaction(async |tx| {
        let balance: Option<i64> = laravel::db::query!(
            tx,
            "UPDATE organizations SET credits_balance = credits_balance + {credits}, updated_at = now() \
             WHERE id = {org_id} RETURNING credits_balance"
        )
        .scalar()
        .await?;
        let Some(balance) = balance else { return Ok(false) };
        let inserted: Option<i64> = laravel::db::query!(
            tx,
            "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, reference) \
             VALUES ({org_id}, {credits}, {balance}, 'purchase', {reference}) \
             ON CONFLICT (organization_id, reference) WHERE kind = 'purchase' DO NOTHING RETURNING id"
        )
        .scalar()
        .await?;
        if inserted.is_none() {
            // Already credited: undo this transaction's balance change
            return Err(laravel::Error::msg("already credited"));
        }
        Ok(true)
    })
    .await;
    match added {
        Ok(added) => Ok(added),
        Err(e) if e.to_string().contains("already credited") => Ok(false),
        Err(e) => Err(e),
    }
}
