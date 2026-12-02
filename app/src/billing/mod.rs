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

/// One pack: 500,000 credits for $15, as today.
pub const CREDIT_PACK: CreditPack = CreditPack { credits: 500_000, price_cents: 1_500, reload_below: 100_000 };
