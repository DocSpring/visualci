//! Refunds and disputes take back the credits the payment bought (terms.md: "If a payment is refunded or disputed,
//! the credits it bought are removed"; sc-9146).
//!
//! A charge is traced to its purchase through Stripe: a pack bought through Checkout by its session (`packs: cs_…`), an
//! automatic pack by its invoice (`auto-reload: in_…`). Each charge's settled state (`credit_reversals`: the share
//! refunded so far, a dispute open) moves with each event, and only the difference is taken back (`refund: ch_…`,
//! `dispute: ch_…` in the ledger), so a retry takes nothing, a partial refund takes its share and a later refund or a
//! dispute the rest. A dispute the organization wins gives back what it took, once (`dispute won: ch_…`). Credits
//! already spent can't be taken back: the balance never goes below zero, and the forgiven part counts as settled, so
//! a pack bought later isn't charged for an old refund.

use laravel::db;
use serde_json::{Value, json};

use super::stripe;

/// What a charge's purchase was: its ledger reference and the credits it added.
pub struct Purchase {
    pub reference: String,
    pub credits: i64,
}

/// The purchase a charge paid for, `None` when it bought no credits (a subscription invoice) or was never credited.
///
/// # Errors
/// When Stripe can't be reached, or on a database error.
pub async fn purchase_of(key: &str, org_id: i64, charge: &Value) -> laravel::Result<Option<Purchase>> {
    let mut references = Vec::new();
    if let Some(intent) = charge["payment_intent"].as_str() {
        let sessions = stripe::get(key, "checkout/sessions", &[("payment_intent", intent.to_string())]).await?;
        if let Some(id) = sessions["data"][0]["id"].as_str() {
            references.push(format!("packs: {id}"));
        }
        // Older API versions name the invoice on the charge; newer ones list it among the invoice's payments.
        let invoice = match charge["invoice"].as_str() {
            Some(id) => Some(id.to_string()),
            None => {
                let query =
                    [("payment[type]", "payment_intent".to_string()), ("payment[payment_intent]", intent.to_string())];
                let payments = stripe::get(key, "invoice_payments", &query).await?;
                payments["data"][0]["invoice"].as_str().map(str::to_string)
            }
        };
        if let Some(id) = invoice {
            references.push(format!("auto-reload: {id}"));
        }
    }
    if references.is_empty() {
        return Ok(None);
    }
    let references = json!(references);
    let row = db::query!(
        "SELECT reference, amount FROM credit_transactions WHERE organization_id = {org_id} AND kind = 'purchase' \
           AND reference IN (SELECT jsonb_array_elements_text({references}::jsonb)) ORDER BY id LIMIT 1"
    )
    .select_one()
    .await?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(Purchase { reference: row.try_get("reference")?, credits: row.try_get("amount")? }))
}

/// What happened to a charge, as one event says.
#[derive(Clone, Copy, Debug)]
pub enum Reversal {
    /// Refunded so far: this many of its purchase's credits (Stripe sends the running total).
    Refunded(i64),
    /// A dispute opened: all its credits.
    Disputed,
    /// The organization won the dispute (or the inquiry closed without a chargeback): what the dispute took comes back.
    DisputeWon,
}

/// Apply `reversal` to charge `charge_id` of `purchase`: the charge's settled state moves (`credit_reversals`) and the
/// difference in credits owed is taken back or given back. What's taken back stops at the balance: credits already
/// spent are forgiven, and the forgiven part counts as settled, so a pack bought later keeps its credits. Returns the
/// change to the balance.
///
/// # Errors
/// On a database error.
pub async fn apply(org_id: i64, charge_id: &str, purchase: &Purchase, reversal: Reversal) -> laravel::Result<i64> {
    let (reference, credits) = (purchase.reference.as_str(), purchase.credits);
    db::transaction(async |tx| {
        let balance: Option<i64> =
            db::query!(tx, "SELECT credits_balance FROM organizations WHERE id = {org_id} FOR UPDATE").scalar().await?;
        let Some(balance) = balance else { return Ok(0) };
        db::query!(
            tx,
            "INSERT INTO credit_reversals (charge_id, organization_id, purchase_reference) \
             VALUES ({charge_id}, {org_id}, {reference}) ON CONFLICT (charge_id) DO NOTHING"
        )
        .insert()
        .await?;
        let row = db::query!(tx, "SELECT refunded_credits, disputed FROM credit_reversals WHERE charge_id = {charge_id}")
            .select_one()
            .await?
            .ok_or_else(|| laravel::Error::msg("the reversal row is gone"))?;
        let (refunded, disputed): (i64, bool) = (row.try_get("refunded_credits")?, row.try_get("disputed")?);
        let owed = |refunded: i64, disputed: bool| if disputed { credits } else { refunded.clamp(0, credits) };
        let (now_refunded, now_disputed) = match reversal {
            Reversal::Refunded(share) => (refunded.max(share.clamp(0, credits)), disputed),
            Reversal::Disputed => (refunded, true),
            Reversal::DisputeWon => (refunded, false),
        };
        let change = if matches!(reversal, Reversal::DisputeWon) {
            // Back to what the refunds alone owe: give back whatever was taken for this charge beyond that. Only
            // once, since the dispute is then closed.
            if disputed {
                let refs = json!([format!("refund: {charge_id}"), format!("dispute: {charge_id}"), format!("dispute won: {charge_id}")]);
                let taken: Option<i64> = db::query!(
                    tx,
                    "SELECT COALESCE(-SUM(amount), 0)::BIGINT FROM credit_transactions \
                     WHERE organization_id = {org_id} AND reference IN (SELECT jsonb_array_elements_text({refs}::jsonb))"
                )
                .scalar()
                .await?;
                (taken.unwrap_or(0) - owed(now_refunded, false)).max(0)
            } else {
                0
            }
        } else {
            -(owed(now_refunded, now_disputed) - owed(refunded, disputed)).clamp(0, balance.max(0))
        };
        db::query!(
            tx,
            "UPDATE credit_reversals SET refunded_credits = {now_refunded}, disputed = {now_disputed}, \
               updated_at = now() WHERE charge_id = {charge_id}"
        )
        .update()
        .await?;
        if change != 0 {
            let (kind, why) = match reversal {
                Reversal::Refunded(_) => ("refund", format!("refund: {charge_id}")),
                Reversal::Disputed => ("refund", format!("dispute: {charge_id}")),
                Reversal::DisputeWon => ("adjustment", format!("dispute won: {charge_id}")),
            };
            let after = balance + change;
            db::query!(tx, "UPDATE organizations SET credits_balance = {after}, updated_at = now() WHERE id = {org_id}")
                .update()
                .await?;
            db::query!(
                tx,
                "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, reference) \
                 VALUES ({org_id}, {change}, {after}, {kind}, {why})"
            )
            .insert()
            .await?;
            tracing::info!(org_id, charge_id, purchase = reference, change, ?reversal, "credits reversed");
        }
        Ok(change)
    })
    .await
}

/// The purchase a charge already reversed belongs to, so a closed dispute needs no Stripe lookup.
///
/// # Errors
/// On a database error.
pub async fn reversed_purchase(org_id: i64, charge_id: &str) -> laravel::Result<Option<Purchase>> {
    let row = db::query!(
        "SELECT r.purchase_reference, t.amount FROM credit_reversals r \
         JOIN credit_transactions t ON t.organization_id = r.organization_id AND t.kind = 'purchase' \
           AND t.reference = r.purchase_reference \
         WHERE r.charge_id = {charge_id} AND r.organization_id = {org_id}"
    )
    .select_one()
    .await?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(Purchase { reference: row.try_get("purchase_reference")?, credits: row.try_get("amount")? }))
}

/// The refunded share of a purchase's credits: `credits × refunded ÷ amount`, rounded down.
#[must_use]
pub fn refunded_share(credits: i64, amount: i64, refunded: i64) -> i64 {
    if amount <= 0 {
        return 0;
    }
    i64::try_from(i128::from(credits) * i128::from(refunded.clamp(0, amount)) / i128::from(amount)).unwrap_or(credits)
}
