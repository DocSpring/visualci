//! The credit ledger: pack credits on `organizations.credits_balance`, and one `credit_transactions` row per change.

use laravel::db;

/// Add (or, with a negative amount, take away) pack credits, recording the transaction. Returns the new balance.
///
/// # Errors
/// When there's no such organization, or on a database error.
pub async fn add_credits(
    organization_id: i64,
    amount: i64,
    kind: &str,
    reference: Option<&str>,
) -> laravel::Result<i64> {
    db::transaction(async |_| {
        let balance: i64 = db::query!(
            "UPDATE organizations SET credits_balance = credits_balance + {amount}, updated_at = now() \
             WHERE id = {organization_id} RETURNING credits_balance"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg(format!("no organization {organization_id}")))?;
        db::query!(
            "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, reference) \
             VALUES ({organization_id}, {amount}, {balance}, {kind}, {reference})"
        )
        .insert()
        .await?;
        Ok(balance)
    })
    .await
}

/// Credit a purchased pack once per reference (a Stripe invoice or checkout session). Returns whether it was added:
/// false when that reference was credited already.
///
/// # Errors
/// On a database error.
pub async fn add_purchased_credits(organization_id: i64, credits: i64, reference: &str) -> laravel::Result<bool> {
    let seen: Option<i64> = db::query!(
        "SELECT id FROM credit_transactions WHERE organization_id = {organization_id} AND kind = 'purchase' \
         AND reference = {reference} LIMIT 1"
    )
    .scalar()
    .await?;
    if seen.is_some() {
        return Ok(false);
    }
    // Two callers that both checked before either inserted (a reload and its `invoice.paid` webhook): the unique index
    // (`credit_transactions_purchase_once`) refuses the second, and its transaction adds nothing.
    match add_credits(organization_id, credits, "purchase", Some(reference)).await {
        Ok(_) => Ok(true),
        Err(e) if e.to_string().contains("credit_transactions_purchase_once") => Ok(false),
        Err(e) => Err(e),
    }
}
