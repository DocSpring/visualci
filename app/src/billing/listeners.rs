//! Billing's side of a build's credits (sc-9146: the Loco server did this, and #132 removed it without a replacement):
//! warnings at 80% and 95% of the month's credits, automatic packs, and the out-of-credits email. A failure here is
//! logged and never fails the build: dispatching awaits these listeners and returns their first error.

use laravel::config::Section;
use laravel::event::{Event, listener};

use super::reload::{self, Reload};
use super::{CREDIT_PACK, plan_by_id};
use crate::config::Stripe;
use crate::domain::{credit_overrides, credits};
use crate::events::{BuildStoppedForCredits, CreditsRanOut, CreditsSpent};
use crate::models::Organization;
use crate::notify::{self, Kind, To};

/// Stripe's secret key, when payments are set up.
fn key(stripe: &Stripe) -> Option<&str> {
    stripe.secret_key.as_deref().map(str::trim).filter(|k| !k.is_empty())
}

async fn reload_quietly(stripe: &Stripe, organization_id: i64) -> Option<Reload> {
    let key = key(stripe)?;
    match reload::auto_reload(key, organization_id).await {
        Ok(r) => Some(r),
        Err(e) => {
            tracing::warn!(organization_id, error = %e, "automatic reload failed");
            None
        }
    }
}

/// A build spent credits: the low-credit warnings, then an automatic pack if the credits left are below the line.
#[listener]
pub async fn after_credits_spent(event: Event<CreditsSpent>, stripe: Section<Stripe>) -> laravel::Result<()> {
    if let Err(e) = credits_low(event.organization_id).await {
        tracing::warn!(org_id = event.organization_id, error = %e, "low-credit email");
    }
    reload_quietly(&stripe, event.organization_id).await;
    Ok(())
}

/// About to stop a build for credits: an automatic pack first, if the organization has them on. The domain checks the
/// credits again afterwards.
#[listener]
pub async fn when_credits_run_out(event: Event<CreditsRanOut>, stripe: Section<Stripe>) -> laravel::Result<()> {
    reload_quietly(&stripe, event.organization_id).await;
    Ok(())
}

/// A build was stopped for credits: the billing contact hears once a month, with a link that buys a pack (Team) or
/// upgrades (Free).
#[listener]
pub async fn when_a_build_stops_for_credits(event: Event<BuildStoppedForCredits>) -> laravel::Result<()> {
    let org_id = event.organization_id;
    let send = async {
        let org = Organization::find_or_fail(org_id).await?;
        let plan = plan_by_id(&org.plan);
        let kind = Kind::OutOfCredits {
            plan: plan.name.to_string(),
            renews: reload::renews_on(org_id).await?,
            packs: plan.credit_packs,
        };
        notify::queue(
            &kind,
            To::Billing(org_id),
            None,
            &format!("out_of_credits:{org_id}:{}", reload::month_key(org_id).await?),
        )
        .await
    };
    if let Err(e) = send.await {
        tracing::warn!(org_id, error = %e, "out-of-credits email");
    }
    Ok(())
}

/// Warn at 80% and 95% of the plan's credits and of the open source pool, once each a month.
async fn credits_low(org_id: i64) -> laravel::Result<()> {
    let org = Organization::find_or_fail(org_id).await?;
    let plan = plan_by_id(&org.plan);
    let renews = reload::renews_on(org.id).await?;
    let month = reload::month_key(org.id).await?;
    if !plan.unlimited {
        let total = credit_overrides::allowance_of(org.id, &org.plan).await?;
        let used = credits::used_this_month(org.id).await?;
        let next = if plan.credit_packs && org.auto_reload_packs > 0 && org.reloads_paused_at.is_none() {
            format!(
                "When they run out, VisualCI buys a pack of {} credits for ${} with the default card, up to {} packs \
                 this month.",
                credits::thousands(CREDIT_PACK.credits),
                CREDIT_PACK.price_cents / 100,
                org.auto_reload_packs
            )
        } else if plan.credit_packs {
            "When they and any pack credits run out, builds stop being compared. Buy a pack, or turn on automatic \
             packs, on the billing page."
                .to_string()
        } else {
            format!(
                "When they run out, builds aren't compared until the credits renew. Team includes {} credits a month.",
                credits::thousands(super::TEAM.included_credits)
            )
        };
        threshold(org.id, false, used, total, &renews, &next, &month).await?;
    }
    let pool_used = credits::pool_used_this_month(org.id).await?;
    if pool_used > 0 {
        let next = "When they run out, open source projects use the plan's credits.".to_string();
        // The pool renews on the 1st (UTC) on every plan, whatever the plan's own billing day.
        let pool = credits::period_at(super::FREE.id, None, credits::now());
        let (pool_renews, pool_month) = match (pool.end.in_tz("UTC"), pool.start.in_tz("UTC")) {
            (Ok(end), Ok(start)) => (end.strftime("%-d %B %Y").to_string(), start.strftime("%Y-%m").to_string()),
            _ => (renews.clone(), month.clone()),
        };
        threshold(org.id, true, pool_used, credits::OPEN_SOURCE_POOL, &pool_renews, &next, &pool_month).await?;
    }
    Ok(())
}

async fn threshold(
    org_id: i64,
    pool: bool,
    used: i64,
    total: i64,
    renews: &str,
    next: &str,
    month: &str,
) -> laravel::Result<()> {
    // Out of credits has its own email.
    if total <= 0 || used >= total {
        return Ok(());
    }
    // The highest threshold passed: 95 before 80, so a jump past both sends one email.
    let Some(percent) = [95u8, 80].into_iter().find(|p| used * 100 >= total * i64::from(*p)) else { return Ok(()) };
    let kind = Kind::CreditsLow {
        pool,
        percent,
        left: total - used,
        total,
        renews: renews.to_string(),
        next: next.to_string(),
    };
    let key = format!("credits_low:{org_id}:{}:{month}:{percent}", if pool { "pool" } else { "plan" });
    notify::queue(&kind, To::Billing(org_id), None, &key).await?;
    Ok(())
}
