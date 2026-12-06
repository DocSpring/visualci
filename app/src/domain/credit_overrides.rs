//! Per-organization credit overrides (sc-8900): staff raise an organization's monthly credits, for a while or until they
//! change it, such as a big open source project that needs more than the standard 1,000,000 open source pool.
//!
//! - **What it replaces:** the plan's monthly allowance (`Plan::included_credits`), and nothing else. While it applies
//!   the organization's allowance is the override's `credits` (never less than the plan's: it only raises it). The open
//!   source pool still comes first for open source projects, and pack credits still come last.
//! - **How long:** through `until`, a UTC date, inclusive, or with no end date (`None`) until staff change or clear it.
//!   It's read whenever the allowance is (`live`), so on the day after its end date the organization is back on the
//!   plan's allowance with nothing to run. A month's credits already used still count, so an organization over the
//!   plan's allowance then stops until the month renews or it buys a pack.
//! - **What customers see:** the billing page's `label` line ("Open source sponsorship: 3,000,000 a month, until
//!   1 June 2027", or "3,000,000 a month" with no end date), never staff's `reason`.
//! - **Who sets it:** staff, through the admin MCP server or `org:set-credits`; each change writes a
//!   `credit_override_audit` row with the allowance before and after.
//! - **The reminder:** a week before it ends, the organization's admins get an email (`credits:override-reminders`,
//!   daily, [`remind`]), once per end date. One with no end date sends none.

use laravel::db;
use laravel::time::{ToSpan, civil::Date};
use serde_json::{Value, json};

use crate::billing::plan_by_id;
use crate::models::{Organization, User};

/// The billing page's label when staff don't give one.
pub const DEFAULT_LABEL: &str = "Raised by VisualCI";

/// How many days before an override ends its organization's admins are emailed.
pub const REMIND_DAYS: i64 = 7;

/// An organization's override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Override {
    pub credits: i64,
    /// The last day it applies (UTC); `None`: until staff change it.
    pub until: Option<Date>,
    pub label: String,
    pub reason: String,
}

impl Override {
    /// What the billing page and the usage answer show.
    #[must_use]
    pub fn public(&self) -> Value {
        json!({ "credits": self.credits, "until": self.until.map(|d| d.to_string()), "label": self.label })
    }

    fn staff(&self) -> Value {
        json!({
            "credits": self.credits,
            "until": self.until.map(|d| d.to_string()),
            "label": self.label,
            "reason": self.reason,
        })
    }

    /// Whether it applies on `day`: through its end date, or always with none.
    #[must_use]
    pub fn applies_on(&self, day: Date) -> bool {
        self.until.is_none_or(|until| until >= day)
    }
}

/// Today, as allowances count time (`credits::now`, UTC).
#[must_use]
pub fn today() -> Date {
    let now = super::credits::now();
    now.in_tz("UTC").map_or_else(|_| laravel::time::civil::date(1970, 1, 1), |z| z.date())
}

/// "1 June 2027".
#[must_use]
pub fn long_date(d: Date) -> String {
    d.strftime("%-d %B %Y").to_string()
}

/// The organization's override, whether or not it still applies.
///
/// # Errors
/// On a database error.
pub async fn of(organization_id: i64) -> laravel::Result<Option<Override>> {
    let rows = db::query!(
        "SELECT credits, until, label, reason FROM credit_overrides WHERE organization_id = {organization_id}"
    )
    .select()
    .await?;
    let Some(r) = rows.first() else { return Ok(None) };
    Ok(Some(Override {
        credits: r.try_get("credits")?,
        until: r.try_get("until")?,
        label: r.try_get("label")?,
        reason: r.try_get("reason")?,
    }))
}

/// The organization's override while it applies (through its `until` date, or with none): `None` once it has ended.
///
/// # Errors
/// On a database error.
pub async fn live(organization_id: i64) -> laravel::Result<Option<Override>> {
    let today = today();
    Ok(of(organization_id).await?.filter(|o| o.applies_on(today)))
}

/// The monthly allowance: the plan's, or a live override's when that's more.
#[must_use]
pub fn allowance(plan_credits: i64, live: Option<&Override>) -> i64 {
    live.map_or(plan_credits, |o| o.credits.max(plan_credits))
}

/// An organization's monthly allowance now.
///
/// # Errors
/// On a database error.
pub async fn allowance_of(organization_id: i64, plan: &str) -> laravel::Result<i64> {
    let plan = plan_by_id(plan);
    Ok(allowance(plan.included_credits, live(organization_id).await?.as_ref()))
}

/// Who changed an override, for the audit row.
#[derive(Debug, Clone, Copy)]
pub enum Actor<'a> {
    /// Staff through the admin MCP server.
    Staff(&'a User),
    /// `org:set-credits`.
    Console,
}

impl Actor<'_> {
    fn user_id(&self) -> Option<i64> {
        match self {
            Self::Staff(u) => Some(u.id),
            Self::Console => None,
        }
    }

    fn name(&self) -> String {
        match self {
            Self::Staff(u) => u.email.clone(),
            Self::Console => "console".to_string(),
        }
    }
}

/// What staff ask for: raise `org`'s monthly credits to `credits` through `until`, or with no end date.
#[derive(Debug, Clone)]
pub struct Change<'a> {
    /// The organization's slug.
    pub org: &'a str,
    pub credits: i64,
    /// The last day it applies (UTC), after today; `None`: until staff change it, with no reminder.
    pub until: Option<Date>,
    /// What the billing page shows; [`DEFAULT_LABEL`] when `None`.
    pub label: Option<&'a str>,
    /// Why, for the audit log (a short sentence).
    pub reason: &'a str,
}

/// A refusal staff can act on (`Err` inside `Ok`), or a server error.
pub type Outcome = laravel::Result<Result<Value, String>>;

fn reason_ok(reason: &str) -> Result<String, String> {
    let reason = reason.trim();
    if reason.chars().count() < 5 {
        return Err("give a reason (a short sentence), for the audit log".to_string());
    }
    Ok(reason.to_string())
}

async fn find_org(slug: &str) -> laravel::Result<Option<Organization>> {
    Organization::by_slug(slug).await
}

/// Set an organization's override (replacing any it had), recording who, the allowance before and after and the
/// reason. Setting the same values again records it again and changes nothing else. Answers the organization, the
/// override, the allowance now and before (`was`).
///
/// Refuses (inner `Err`) an unknown organization, a missing reason, an end date (when given) that isn't after today, credits that
/// don't raise the plan's allowance, an unlimited plan and a label over 60 characters.
///
/// # Errors
/// On a database error.
pub async fn set(change: Change<'_>, by: Actor<'_>) -> Outcome {
    let reason = match reason_ok(change.reason) {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    let Some(org) = find_org(change.org).await? else {
        return Ok(Err(format!("no organization {}", change.org)));
    };
    let plan = plan_by_id(&org.plan);
    if plan.unlimited {
        return Ok(Err(format!("{} is on the {} plan, which has no limit to raise", org.slug, plan.name)));
    }
    if change.credits <= plan.included_credits {
        return Ok(Err(format!(
            "an override raises the allowance: {} credits isn't more than the {} plan's {}",
            super::credits::thousands(change.credits),
            plan.name,
            super::credits::thousands(plan.included_credits)
        )));
    }
    let today = today();
    if let Some(until) = change.until
        && until <= today
    {
        return Ok(Err(format!("the end date must be after today ({today}); it was {until}")));
    }
    let label = change.label.map(str::trim).filter(|l| !l.is_empty()).unwrap_or(DEFAULT_LABEL).to_string();
    if label.chars().count() > 60 {
        return Ok(Err("the label is what the billing page shows: at most 60 characters".to_string()));
    }
    let before = live(org.id).await?;
    let was = allowance(plan.included_credits, before.as_ref());
    let new = Override { credits: change.credits, until: change.until, label, reason };
    let now_allowance = allowance(plan.included_credits, Some(&new));
    let (org_id, credits, until, label, reason) =
        (org.id, new.credits, new.until, new.label.clone(), new.reason.clone());
    let (user_id, actor) = (by.user_id(), by.name());
    db::transaction(async |_| {
        db::query!(
            "INSERT INTO credit_overrides (organization_id, credits, until, label, reason, set_by) \
             VALUES ({org_id}, {credits}, {until}, {label}, {reason}, {user_id}) \
             ON CONFLICT (organization_id) DO UPDATE SET credits = EXCLUDED.credits, until = EXCLUDED.until, \
               label = EXCLUDED.label, reason = EXCLUDED.reason, set_by = EXCLUDED.set_by, updated_at = now()"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO credit_override_audit (organization_id, user_id, actor, old_allowance, new_allowance, \
               credits, until, label, reason) \
             VALUES ({org_id}, {user_id}, {actor}, {was}, {now_allowance}, {credits}, {until}, {label}, {reason})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    tracing::info!(org = %org.slug, credits, until = ?until, actor = %by.name(), "credit override set");
    Ok(Ok(json!({
        "org": org.slug,
        "override": new.staff(),
        "allowance": now_allowance,
        "was": { "allowance": was, "override": before.as_ref().map(Override::staff) },
    })))
}

/// End an organization's override now, recording it like [`set`]. Refuses an unknown organization, a missing reason
/// and an organization with no override.
///
/// # Errors
/// On a database error.
pub async fn clear(org: &str, reason: &str, by: Actor<'_>) -> Outcome {
    let reason = match reason_ok(reason) {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    let Some(org) = find_org(org).await? else {
        return Ok(Err(format!("no organization {org}")));
    };
    let Some(before) = of(org.id).await? else {
        return Ok(Err(format!("{} has no credit override", org.slug)));
    };
    let plan = plan_by_id(&org.plan);
    let today = today();
    let was = allowance(plan.included_credits, Some(&before).filter(|o| o.applies_on(today)));
    let now_allowance = plan.included_credits;
    let (org_id, user_id, actor) = (org.id, by.user_id(), by.name());
    db::transaction(async |_| {
        db::query!("DELETE FROM credit_overrides WHERE organization_id = {org_id}").delete().await?;
        db::query!(
            "INSERT INTO credit_override_audit (organization_id, user_id, actor, old_allowance, new_allowance, reason) \
             VALUES ({org_id}, {user_id}, {actor}, {was}, {now_allowance}, {reason})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    tracing::info!(org = %org.slug, actor = %by.name(), "credit override cleared");
    Ok(Ok(json!({
        "org": org.slug,
        "override": null,
        "allowance": now_allowance,
        "was": { "allowance": was, "override": before.staff() },
    })))
}

/// Email the admins of each organization whose override ends within [`REMIND_DAYS`] days (today included; one with no
/// end date never does): once per
/// organization and end date, so a run that's repeated sends nothing new, and an override extended to a later date is
/// reminded again before that one. Returns how many emails were queued.
///
/// # Errors
/// On a database error.
pub async fn remind() -> laravel::Result<usize> {
    let today = today();
    let last = today.checked_add(REMIND_DAYS.days()).map_err(|e| laravel::Error::msg(e.to_string()))?;
    let rows = db::query!(
        "SELECT c.organization_id, c.credits, c.until, c.label, o.plan FROM credit_overrides c \
         JOIN organizations o ON o.id = c.organization_id \
         WHERE c.until >= {today} AND c.until <= {last} ORDER BY c.organization_id"
    )
    .select()
    .await?;
    let mut queued = 0;
    for r in rows {
        let org_id: i64 = r.try_get("organization_id")?;
        let until: Date = r.try_get("until")?;
        let plan = plan_by_id(&r.try_get::<String>("plan")?);
        let kind = crate::notify::Kind::CreditOverrideEnding {
            label: r.try_get("label")?,
            credits: r.try_get("credits")?,
            until: long_date(until),
            plan: plan.name.to_string(),
            plan_credits: plan.included_credits,
        };
        let key = format!("{}:{org_id}:{until}", kind.name());
        queued += crate::notify::queue(&kind, crate::notify::To::Admins(org_id), Some(org_id), &key).await?;
    }
    Ok(queued)
}
