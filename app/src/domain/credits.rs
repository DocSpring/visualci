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
        Err(e) if db::is_unique_violation(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// A plan. Builds use credits: 1 per snapshot checked, 5 per text diff, 10 per image diff and 20 per PDF page drawn.
#[derive(Debug, Clone, Copy, serde::Serialize)]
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

/// Credits a month each organization gets for its open source projects, on any plan: their builds use this pool
/// first, then the plan's allowance and packs like any other project.
pub const OPEN_SOURCE_POOL: i64 = 1_000_000;

/// A prepaid credit pack, used after the month's allowance. Pack credits don't expire.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct CreditPack {
    pub credits: i64,
    pub price_cents: i64,
    /// An automatic reload buys a pack when the credits left (allowance and packs) fall below this.
    pub reload_below: i64,
}

pub const CREDIT_PACK: CreditPack = CreditPack { credits: 500_000, price_cents: 1_500, reload_below: 100_000 };
/// Most automatic reloads an organization can allow in a month.
pub const MAX_AUTO_RELOAD_PACKS: i32 = 50;

/// What each thing costs in credits, for the billing page and the MCP server.
#[must_use]
pub fn credit_rates() -> serde_json::Value {
    use super::builds::{
        CREDITS_PER_IMAGE_DIFF, CREDITS_PER_RENDERED_PAGE, CREDITS_PER_SNAPSHOT_CHECK, CREDITS_PER_TEXT_DIFF,
    };
    serde_json::json!({
        "snapshot_check": CREDITS_PER_SNAPSHOT_CHECK,
        "text_diff": CREDITS_PER_TEXT_DIFF,
        "image_diff": CREDITS_PER_IMAGE_DIFF,
        "rendered_page": CREDITS_PER_RENDERED_PAGE,
    })
}

/// Who a spend is for: the project, and whether it draws from the open source pool.
#[derive(Debug, Clone, Copy)]
pub struct Spender {
    pub project_id: i64,
    pub open_source: bool,
}

impl Spender {
    #[must_use]
    pub fn of(project: &crate::models::Project) -> Self {
        Self { project_id: project.id, open_source: counts_as_open_source(project) }
    }
}

/// Whether a project's credits come from the open source pool: the forge verified it, it's public on VisualCI, and
/// staff haven't withdrawn it.
#[must_use]
pub fn counts_as_open_source(p: &crate::models::Project) -> bool {
    p.open_source && p.public && !p.open_source_withdrawn
}

/// The time, as allowances count it. `VISUALCI_NOW` (RFC 3339) stands in for the clock for VisualCI's own screenshots
/// of seeded data; it's never set in production. Tests move Laravel's clock instead.
#[must_use]
pub fn now() -> laravel::time::Timestamp {
    std::env::var("VISUALCI_NOW").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| laravel::now().timestamp())
}

/// The start of the current calendar month, UTC: when allowances renew.
#[must_use]
pub fn month_start() -> laravel::time::Timestamp {
    use laravel::time::civil;
    let now = now();
    let Ok(today) = now.in_tz("UTC").map(|z| z.date()) else { return now };
    civil::date(today.year(), today.month(), 1).at(0, 0, 0, 0).in_tz("UTC").map_or(now, |z| z.timestamp())
}

/// The start of next month: when this month's allowance renews.
#[must_use]
pub fn renews_at() -> Option<laravel::time::Timestamp> {
    use laravel::time::ToSpan;
    month_start().in_tz("UTC").ok()?.checked_add(1.month()).ok().map(|z| z.timestamp())
}

/// "1,000,000".
#[must_use]
pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// The plan's credits used this month: everything open source projects didn't take from their pool.
///
/// # Errors
/// On a database error.
pub async fn used_this_month(organization_id: i64) -> laravel::Result<i64> {
    let since = month_start();
    Ok(db::query!(
        "SELECT (COALESCE(-SUM(amount) - SUM(open_source_credits), 0))::BIGINT FROM credit_transactions \
         WHERE organization_id = {organization_id} AND kind IN ('build', 'render', 'gallery') AND created_at >= {since}"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

/// Credits the organization's open source projects took from the pool this month.
///
/// # Errors
/// On a database error.
pub async fn pool_used_this_month(organization_id: i64) -> laravel::Result<i64> {
    let since = month_start();
    Ok(db::query!(
        "SELECT (COALESCE(SUM(open_source_credits), 0))::BIGINT FROM credit_transactions \
         WHERE organization_id = {organization_id} AND created_at >= {since}"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

/// Credits left: what's left of this month's allowance, plus pack credits.
///
/// # Errors
/// On a database error.
pub async fn credits_left(org: &crate::models::Organization) -> laravel::Result<i64> {
    let plan = plan_by_id(&org.plan);
    if plan.unlimited {
        return Ok(i64::MAX);
    }
    Ok((plan.included_credits - used_this_month(org.id).await?).max(0) + org.credits_balance.max(0))
}

/// Whether this month's allowance and every pack credit are used up: new builds stop until the month renews or
/// someone buys a pack.
///
/// # Errors
/// On a database error.
pub async fn out_of_credits(org: &crate::models::Organization) -> laravel::Result<bool> {
    let plan = plan_by_id(&org.plan);
    if plan.unlimited {
        return Ok(false);
    }
    Ok(org.credits_balance <= 0 && used_this_month(org.id).await? >= plan.included_credits)
}

/// Whether a project's next build has nothing to spend: an open source project still has the pool while it lasts.
///
/// # Errors
/// On a database error.
pub async fn out_of_credits_for(org: &crate::models::Organization, spender: Spender) -> laravel::Result<bool> {
    if spender.open_source && pool_used_this_month(org.id).await? < OPEN_SOURCE_POOL {
        return Ok(false);
    }
    out_of_credits(org).await
}

/// Why an organization's builds can't be compared now, for an agent to act on: `None` while it has credits. `spender`
/// is the project asking (an open source one still has the pool); `None` asks about the plan's credits. The `message`
/// is one plain line an agent can pass on to its person as it is.
///
/// # Errors
/// On a database error.
pub async fn blocked(
    org: &crate::models::Organization,
    app_url: &str,
    spender: Option<Spender>,
) -> laravel::Result<Option<serde_json::Value>> {
    let out = match spender {
        Some(s) => out_of_credits_for(org, s).await?,
        None => out_of_credits(org).await?,
    };
    if !out {
        return Ok(None);
    }
    let plan = plan_by_id(&org.plan);
    let used = used_this_month(org.id).await?;
    let billing = format!("{}/{}/billing", app_url.trim_end_matches('/'), org.slug);
    let renews_at = renews_at();
    let renews = renews_at
        .map_or_else(String::new, |t| t.in_tz("UTC").map(|z| z.strftime("%-d %B %Y").to_string()).unwrap_or_default());
    let fix = |action: &str, label: &str| serde_json::json!({ "action": action, "label": label, "url": billing });
    let (fixes, what) = if plan.credit_packs {
        // Automatic packs need a card; they pause after a declined payment, and stop at the monthly limit.
        let auto = if org.stripe_customer_id.is_none() || org.auto_reload_packs == 0 {
            fix("turn_on_auto_buy", "Turn on automatic packs, with a card")
        } else if org.reloads_paused_at.is_some() {
            fix("resume_auto_buy", "Update the card and resume automatic packs")
        } else {
            fix("raise_auto_buy_limit", "Raise the monthly limit on automatic packs")
        };
        (vec![fix("buy_pack", "Buy a credit pack"), auto], "buy a credit pack or turn on automatic packs")
    } else {
        (vec![fix("upgrade", "Upgrade to Team")], "upgrade to Team")
    };
    let message = format!(
        "{} is out of VisualCI credits until {renews}: it has used all {} credits on the {} plan, so builds aren't \
         compared. An admin can {what} at {billing}",
        org.name,
        thousands(plan.included_credits),
        plan.name,
    );
    Ok(Some(serde_json::json!({
        "reason": "out_of_credits",
        "plan": plan.name,
        "credits_used": used,
        "credits_limit": plan.included_credits,
        "pack_credits": org.credits_balance.max(0),
        "renews_at": renews_at.map(|t| t.to_string()),
        "fixes": fixes,
        "billing_url": billing,
        "message": message,
    })))
}

/// Spend credits: from the open source pool first (for an open source project), then this month's allowance, then
/// pack credits (which can go below zero by one build's worth). Records one transaction for the whole amount.
///
/// # Errors
/// On a database error.
pub async fn spend(
    organization_id: i64,
    credits: i64,
    kind: &str,
    reference: Option<&str>,
    spender: Option<Spender>,
    build_id: Option<i64>,
) -> laravel::Result<()> {
    db::transaction(async |_| {
        let (balance, from_pool) = take(organization_id, credits, spender).await?;
        let (amount, project_id) = (-credits, spender.map(|s| s.project_id));
        db::query!(
            "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, reference, project_id, \
               open_source_credits, build_id) \
             VALUES ({organization_id}, {amount}, {balance}, {kind}, {reference}, {project_id}, {from_pool}, {build_id})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

/// Spend credits for gallery images served from VisualCI's own servers, as [`spend`] does, but added to one row per
/// project and UTC day (`kind = 'gallery'`, `day`), not one row per image: a busy public page would otherwise write a
/// row for every request. Kept even when the organization is out of credits, so a customer's page keeps working. Past
/// `daily_cap` credits in the project's day, nothing more is charged (`false`): a customer isn't billed without limit
/// for a page someone hammers.
///
/// # Errors
/// On a database error.
pub async fn spend_gallery(project: &crate::models::Project, credits: i64, daily_cap: i64) -> laravel::Result<bool> {
    let spender = Spender::of(project);
    let (organization_id, project_id) = (project.organization_id, project.id);
    // The day as allowances count time (`now`).
    let day = now().in_tz("UTC").map_err(|e| laravel::Error::msg(e.to_string()))?.date();
    db::transaction(async |_| {
        let today: i64 = db::query!(
            "SELECT -amount FROM credit_transactions \
             WHERE organization_id = {organization_id} AND project_id = {project_id} AND day = {day} AND kind = 'gallery'"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        if today + credits > daily_cap {
            return Ok(false);
        }
        let (balance, from_pool) = take(organization_id, credits, Some(spender)).await?;
        let amount = -credits;
        db::query!(
            "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, project_id, \
               open_source_credits, day) \
             VALUES ({organization_id}, {amount}, {balance}, 'gallery', {project_id}, {from_pool}, {day}) \
             ON CONFLICT (organization_id, project_id, day) WHERE kind = 'gallery' DO UPDATE SET \
               amount = credit_transactions.amount + EXCLUDED.amount, balance_after = EXCLUDED.balance_after, \
               open_source_credits = credit_transactions.open_source_credits + EXCLUDED.open_source_credits, \
               updated_at = now()"
        )
        .insert()
        .await?;
        Ok(true)
    })
    .await
}

/// Take credits from the organization, inside the caller's transaction: from the open source pool first (for an open
/// source project), then this month's allowance, then pack credits. Returns the pack balance after and how many came
/// from the pool.
async fn take(organization_id: i64, credits: i64, spender: Option<Spender>) -> laravel::Result<(i64, i64)> {
    let plan: String = db::query!("SELECT plan FROM organizations WHERE id = {organization_id} FOR UPDATE")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg(format!("no organization {organization_id}")))?;
    let plan = plan_by_id(&plan);
    let from_pool = match spender {
        Some(s) if s.open_source && credits > 0 => {
            (OPEN_SOURCE_POOL - pool_used_this_month(organization_id).await?).clamp(0, credits)
        }
        _ => 0,
    };
    let for_plan = credits - from_pool;
    // Unlimited plans never touch pack credits; the transaction still records what was used.
    let from_packs = if plan.unlimited {
        0
    } else {
        let allowance_left = (plan.included_credits - used_this_month(organization_id).await?).max(0);
        (for_plan - allowance_left).clamp(0, for_plan.max(0))
    };
    let balance: i64 = db::query!(
        "UPDATE organizations SET credits_balance = credits_balance - {from_packs}, updated_at = now() \
         WHERE id = {organization_id} RETURNING credits_balance"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    Ok((balance, from_pool))
}

/// Automatic reloads (pack purchases) this month.
///
/// # Errors
/// On a database error.
pub async fn reloads_this_month(organization_id: i64) -> laravel::Result<i64> {
    let since = month_start();
    Ok(db::query!(
        "SELECT COUNT(*) FROM credit_transactions WHERE organization_id = {organization_id} AND kind = 'purchase' \
           AND reference LIKE 'auto-reload%' AND created_at >= {since}"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

/// The organization's open source projects (verified, public, not withdrawn).
///
/// # Errors
/// On a database error.
pub async fn open_source_projects(organization_id: i64) -> laravel::Result<i64> {
    Ok(db::query!(
        "SELECT COUNT(*) FROM projects WHERE organization_id = {organization_id} AND open_source AND public \
           AND NOT open_source_withdrawn"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

/// The plan, this month's credits, pack credits and what things cost, as the web app and the MCP server show them.
///
/// # Errors
/// On a database error.
pub async fn usage(org: &crate::models::Organization) -> laravel::Result<serde_json::Value> {
    let plan = plan_by_id(&org.plan);
    let used = used_this_month(org.id).await?;
    Ok(serde_json::json!({
        "plan": plan,
        "credits_this_month": used,
        "included_credits": plan.included_credits,
        "pack_credits": org.credits_balance.max(0),
        "credit_pack": CREDIT_PACK,
        "auto_reload_packs": org.auto_reload_packs,
        "reloads_this_month": reloads_this_month(org.id).await?,
        "rates": credit_rates(),
        "renews_at": renews_at().map(|t| t.to_string()),
        "out_of_credits": !plan.unlimited && used >= plan.included_credits && org.credits_balance <= 0,
        "unlimited": plan.unlimited,
        "billing_problem": org.billing_problem,
        // The open source pool: shown when the organization has open source projects or used the pool this month.
        "open_source": {
            "pool": OPEN_SOURCE_POOL,
            "used": pool_used_this_month(org.id).await?,
            "projects": open_source_projects(org.id).await?,
        },
        "reloads_paused": org.reloads_paused_at.is_some(),
    }))
}
