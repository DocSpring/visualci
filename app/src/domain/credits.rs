//! The credit ledger: pack credits on `organizations.credits_balance`, and one `credit_transactions` row per change.

use laravel::db;

use super::credit_overrides;
use crate::billing::{CREDIT_PACK, plan_by_id};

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

/// Credits a month each organization gets for its open source projects, on any plan: their builds use this pool
/// first, then the plan's allowance and packs like any other project.
pub const OPEN_SOURCE_POOL: i64 = 1_000_000;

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

/// Who a spend is for: the project, whether it draws from the open source pool, and whether it may draw only from it.
#[derive(Debug, Clone, Copy)]
pub struct Spender {
    pub project_id: i64,
    pub open_source: bool,
    /// A fork pull request's build (sc-12111): a stranger starts it, so it never spends the organization's own
    /// credits. It stops when the pool runs out.
    pub pool_only: bool,
    /// That build's id: one fork takes at most [`FORK_SHARE_PER_FORK`] of the forks' share.
    pub fork_build: Option<i64>,
}

impl Spender {
    #[must_use]
    pub fn of(project: &crate::models::Project) -> Self {
        Self { project_id: project.id, open_source: counts_as_open_source(project), pool_only: false, fork_build: None }
    }

    /// For one of the project's builds: a fork pull request's draws only from the pool.
    #[must_use]
    pub fn for_build(project: &crate::models::Project, build: &crate::models::Build) -> Self {
        Self { pool_only: build.from_fork, fork_build: build.from_fork.then_some(build.id), ..Self::of(project) }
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

/// An organization's allowance period: its monthly credits count from `start`, and renew at `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: laravel::time::Timestamp,
    pub end: laravel::time::Timestamp,
}

/// The allowance period around `now` (sc-9388): Team with a subscription renews at 00:00 UTC on its billing day, a whole
/// number of months after `anchor`'s day, as Stripe bills (an anchor on the 31st renews on the last day of shorter
/// months). Free, and Team set by hand without a subscription, renew on the 1st of each month, UTC. Periods start at
/// midnight so a gallery's day of charges (one row per UTC day, `spend_gallery`) falls in one period: renewing at the
/// anchor's time of day would leave the rest of that day's charges in a row dated before the period, never counted.
#[must_use]
pub fn period_at(plan: &str, anchor: Option<laravel::time::Timestamp>, now: laravel::time::Timestamp) -> Period {
    use laravel::time::ToSpan;
    let calendar = || {
        use laravel::time::civil;
        let Ok(today) = now.in_tz("UTC").map(|z| z.date()) else { return Period { start: now, end: now } };
        let start = civil::date(today.year(), today.month(), 1).at(0, 0, 0, 0).in_tz("UTC");
        let end = start.as_ref().ok().and_then(|z| z.checked_add(1.month()).ok());
        match (start, end) {
            (Ok(start), Some(end)) => Period { start: start.timestamp(), end: end.timestamp() },
            _ => Period { start: now, end: now },
        }
    };
    let Some(anchor) = anchor.filter(|_| plan == crate::billing::TEAM.id) else { return calendar() };
    let (Ok(a), Ok(n)) = (anchor.in_tz("UTC").and_then(|z| z.start_of_day()), now.in_tz("UTC")) else {
        return calendar();
    };
    // Every period starts from the anchor itself (not the previous period), so a 31st comes back after a short month.
    let nth = |k: i64| a.checked_add(k.months()).ok().map(|z| z.timestamp());
    let mut k = (i64::from(n.year()) - i64::from(a.year())) * 12 + i64::from(n.month()) - i64::from(a.month());
    while nth(k).is_some_and(|start| start > now) {
        k -= 1;
    }
    while nth(k + 1).is_some_and(|next| next <= now) {
        k += 1;
    }
    match (nth(k), nth(k + 1)) {
        (Some(start), Some(end)) => Period { start, end },
        _ => calendar(),
    }
}

/// An organization's allowance period now.
///
/// # Errors
/// On a database error.
pub async fn period(organization_id: i64) -> laravel::Result<Period> {
    let row = db::query!("SELECT plan, allowance_anchor, team_ends_at FROM organizations WHERE id = {organization_id}")
        .select_one()
        .await?
        .ok_or_else(|| laravel::Error::msg(format!("no organization {organization_id}")))?;
    let plan: String = row.try_get("plan")?;
    let anchor = row.try_get("allowance_anchor")?;
    let now = now();
    Ok(ending(period_at(&plan, anchor, now), &plan, anchor, row.try_get("team_ends_at")?, now))
}

/// A cancelling Team subscription's period (sc-9146): no new period starts on or after the day it ends (periods start
/// at 00:00 UTC, Stripe ends the subscription later that day at the anchor's time), so the last one it paid for runs to
/// `ends` instead. Once Stripe ends it, the organization is on Free; an `ends` already past (a deletion that hasn't
/// arrived) changes nothing.
#[must_use]
pub fn ending(
    period: Period,
    plan: &str,
    anchor: Option<laravel::time::Timestamp>,
    ends: Option<laravel::time::Timestamp>,
    now: laravel::time::Timestamp,
) -> Period {
    let Some(ends) = ends.filter(|e| plan == crate::billing::TEAM.id && now < *e) else { return period };
    let Ok(day) = ends.in_tz("UTC").and_then(|z| z.start_of_day()).map(|z| z.timestamp()) else { return period };
    if period.start < day {
        return period;
    }
    let before = period_at(plan, anchor, period.start - laravel::time::SignedDuration::from_secs(1));
    Period { start: before.start, end: ends.max(before.end) }
}

/// When an organization's allowance renews: the end of its period.
///
/// # Errors
/// On a database error.
pub async fn renews_at(organization_id: i64) -> laravel::Result<laravel::time::Timestamp> {
    Ok(period(organization_id).await?.end)
}

/// "1,000,000".
pub use visualci_core::thousands;

/// The plan's credits used this month: everything open source projects didn't take from their pool.
///
/// # Errors
/// On a database error.
pub async fn used_this_month(organization_id: i64) -> laravel::Result<i64> {
    let since = period(organization_id).await?.start;
    Ok(db::query!(
        "SELECT (COALESCE(-SUM(amount) - SUM(open_source_credits), 0))::BIGINT FROM credit_transactions \
         WHERE organization_id = {organization_id} AND kind IN ('build', 'render', 'gallery') AND created_at >= {since}"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

/// Credits the organization's open source projects took from the pool this month: a calendar month (UTC) on every
/// plan, so moving to Team mid-month, which starts Team's own period, doesn't start a second pool (sc-9146).
///
/// # Errors
/// On a database error.
pub async fn pool_used_this_month(organization_id: i64) -> laravel::Result<i64> {
    let since = period_at(crate::billing::FREE.id, None, now()).start;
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
    let allowance = credit_overrides::allowance_of(org.id, &org.plan).await?;
    Ok((allowance - used_this_month(org.id).await?).max(0) + org.credits_balance.max(0))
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
    let allowance = credit_overrides::allowance_of(org.id, &org.plan).await?;
    Ok(org.credits_balance <= 0 && used_this_month(org.id).await? >= allowance)
}

/// Whether a project's next build has nothing to spend: an open source project still has the pool while it lasts.
///
/// # Errors
/// On a database error.
pub async fn out_of_credits_for(org: &crate::models::Organization, spender: Spender) -> laravel::Result<bool> {
    if spender.pool_only {
        return Ok(!spender.open_source || pool_left_for_forks(org.id, spender.fork_build).await? <= 0);
    }
    if spender.open_source && pool_used_this_month(org.id).await? < OPEN_SOURCE_POOL {
        return Ok(false);
    }
    out_of_credits(org).await
}

/// Builds from fork pull requests share at most this much of an organization's open source pool a month (sc-12111):
/// strangers start them, so they can't use up the pool the project's own builds draw on.
pub const FORK_POOL_SHARE: i64 = OPEN_SOURCE_POOL / 4;

/// One fork (a pull request's head repository) takes at most this much of the forks' share a month, and so does one
/// pull request author, so a stranger's few pull requests can't use it up for everyone else's.
pub const FORK_SHARE_PER_FORK: i64 = FORK_POOL_SHARE / 5;

/// What a fork pull request's build may still take from the pool this month: the pool's rest, within the forks' share
/// and its own fork's part of it.
async fn pool_left_for_forks(organization_id: i64, build_id: Option<i64>) -> laravel::Result<i64> {
    let since = period_at(crate::billing::FREE.id, None, now()).start;
    // The build's fork and author, by the ids GitHub gave when the build was made (`http::api::fork_builds`)
    let who = match build_id {
        Some(id) => db::query!(
            "SELECT environment_info->>'head_repository_id' AS head, environment_info->>'pull_request_author_id' AS author \
             FROM builds WHERE id = {id}"
        )
        .select()
        .await?
        .into_iter()
        .next(),
        None => None,
    };
    let (head, author): (Option<String>, Option<String>) = match who {
        Some(r) => (r.try_get("head")?, r.try_get("author")?),
        None => (None, None),
    };
    let row = db::query!(
        "SELECT (COALESCE(SUM(t.open_source_credits), 0))::BIGINT AS forks, \
           (COALESCE(SUM(t.open_source_credits) FILTER (WHERE b.environment_info->>'head_repository_id' = {head}), 0)) \
             ::BIGINT AS this_fork, \
           (COALESCE(SUM(t.open_source_credits) \
             FILTER (WHERE b.environment_info->>'pull_request_author_id' = {author}), 0))::BIGINT AS this_author \
         FROM credit_transactions t JOIN builds b ON b.id = t.build_id \
         WHERE t.organization_id = {organization_id} AND t.created_at >= {since} AND b.from_fork"
    )
    .select()
    .await?
    .into_iter()
    .next();
    let (forks, this_fork, this_author) = match row {
        Some(r) => (r.try_get::<i64>("forks")?, r.try_get::<i64>("this_fork")?, r.try_get::<i64>("this_author")?),
        None => (0, 0, 0),
    };
    let pool = OPEN_SOURCE_POOL - pool_used_this_month(organization_id).await?;
    let one = FORK_SHARE_PER_FORK - this_fork.max(this_author);
    Ok(pool.min(FORK_POOL_SHARE - forks).min(one).max(0))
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
    let allowance = credit_overrides::allowance_of(org.id, &org.plan).await?;
    let used = used_this_month(org.id).await?;
    let billing = format!("{}/{}/billing", app_url.trim_end_matches('/'), org.slug);
    let renews_at = Some(renews_at(org.id).await?);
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
        thousands(allowance),
        plan.name,
    );
    Ok(Some(serde_json::json!({
        "reason": "out_of_credits",
        "plan": plan.name,
        "credits_used": used,
        "credits_limit": allowance,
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
        // A fork pull request's build records only what the pool paid: the rest was forgiven, never the allowance's
        let paid = if spender.is_some_and(|s| s.pool_only) { from_pool } else { credits };
        let (amount, project_id) = (-paid, spender.map(|s| s.project_id));
        // Stamped with the app's clock, which periods are counted by, not the database's.
        let at = now();
        db::query!(
            "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, reference, project_id, \
               open_source_credits, build_id, created_at) \
             VALUES ({organization_id}, {amount}, {balance}, {kind}, {reference}, {project_id}, {from_pool}, {build_id}, \
               {at})"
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
        let (amount, at) = (-credits, now());
        db::query!(
            "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, project_id, \
               open_source_credits, day, created_at) \
             VALUES ({organization_id}, {amount}, {balance}, 'gallery', {project_id}, {from_pool}, {day}, {at}) \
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
    let row = db::query!("SELECT plan, credits_balance FROM organizations WHERE id = {organization_id} FOR UPDATE")
        .select_one()
        .await?
        .ok_or_else(|| laravel::Error::msg(format!("no organization {organization_id}")))?;
    let plan: String = row.try_get("plan")?;
    let balance_before: i64 = row.try_get("credits_balance")?;
    let allowance = credit_overrides::allowance_of(organization_id, &plan).await?;
    let plan = plan_by_id(&plan);
    let from_pool = match spender {
        // Under the organization's row lock, so fork builds charged at once never spill past their share
        Some(s) if s.pool_only && s.open_source && credits > 0 => {
            pool_left_for_forks(organization_id, s.fork_build).await?.min(credits)
        }
        Some(s) if s.open_source && credits > 0 => {
            (OPEN_SOURCE_POOL - pool_used_this_month(organization_id).await?).clamp(0, credits)
        }
        _ => 0,
    };
    // A fork pull request's build never spends the organization's own credits: what the pool can't cover is forgiven
    let for_plan = if spender.is_some_and(|s| s.pool_only) { 0 } else { credits - from_pool };
    // Unlimited plans never touch pack credits; the transaction still records what was used.
    let from_packs = if plan.unlimited {
        0
    } else {
        let allowance_left = (allowance - used_this_month(organization_id).await?).max(0);
        let over = (for_plan - allowance_left).clamp(0, for_plan.max(0));
        // A plan without packs (Free) never owes credits (sc-9146, Nathan, 4 Dec 2026): what a build uses past the
        // allowance comes out of pack credits left from an earlier plan, and the rest is forgiven, never carried into
        // the first pack bought after upgrading. On Team the next pack pays it.
        if plan.credit_packs { over } else { over.min(balance_before.max(0)) }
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
    let since = period(organization_id).await?.start;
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
           AND NOT open_source_withdrawn AND deleted_at IS NULL"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

/// The plan, this month's credits, pack credits and what things cost, as the web app and the MCP server show them.
/// `included_credits` is this month's allowance: the plan's, or a staff override's while it applies, which then shows
/// as `credit_override` (`credits`, `until` and the `label` the billing page shows; left out when there's none).
///
/// # Errors
/// On a database error.
pub async fn usage(org: &crate::models::Organization) -> laravel::Result<serde_json::Value> {
    let plan = plan_by_id(&org.plan);
    let used = used_this_month(org.id).await?;
    let live = credit_overrides::live(org.id).await?;
    let allowance = credit_overrides::allowance(plan.included_credits, live.as_ref());
    let (pool_used, oss) = (pool_used_this_month(org.id).await?, open_source_projects(org.id).await?);
    let q = super::quotas::Quota {
        plan_name: plan.name,
        unlimited: plan.unlimited,
        included_credits: allowance,
        plan_used: used,
        plan_projects: super::quotas::plan_projects(org.id).await?,
        pool_used,
        open_source_projects: oss,
    };
    let quotas = super::quotas::shown(oss, q.plan_projects, pool_used, used);
    let mut usage = serde_json::json!({
        "plan": plan,
        "credits_this_month": used,
        "included_credits": allowance,
        "pack_credits": org.credits_balance.max(0),
        "credit_pack": CREDIT_PACK,
        "auto_reload_packs": org.auto_reload_packs,
        "reloads_this_month": reloads_this_month(org.id).await?,
        "rates": credit_rates(),
        "renews_at": renews_at(org.id).await?.to_string(),
        "out_of_credits": !plan.unlimited && used >= allowance && org.credits_balance <= 0,
        "unlimited": plan.unlimited,
        "billing_problem": org.billing_problem,
        // The open source pool: open source projects use it before the plan.
        "open_source": {
            "pool": OPEN_SOURCE_POOL,
            "used": pool_used,
            "projects": oss,
        },
        // Which quotas to show (`plan`, `open_source`), the projects on the plan, and a sentence saying which projects
        // draw on which: the web app and the MCP server show the same (domain::quotas).
        "quotas": quotas,
        "plan_projects": q.plan_projects,
        "summary": super::quotas::summary(&quotas, &q),
        "reloads_paused": org.reloads_paused_at.is_some(),
    });
    if let Some(o) = live.filter(|_| !plan.unlimited) {
        usage["credit_override"] = o.public();
    }
    Ok(usage)
}
