//! Which of an organization's two monthly quotas it's shown, and one sentence saying which projects draw on which
//! (Nathan, 10 Dec 2026: the open source pool was a sub-line on the billing page, and confused a customer, our agents
//! and him).
//!
//! - **The plan's credits** pay for private projects, and for open source projects once the pool is used up.
//! - **The open source pool** (`credits::OPEN_SOURCE_POOL` a month) pays first for projects that are public here with
//!   a public repository under an OSI-approved licence.
//!
//! An organization with only open source projects is shown only the pool, until its projects start drawing on the
//! plan (the pool is used up). One with only private projects is shown only the plan, unless an open source project
//! used the pool earlier this month. One with both, and a newcomer with no projects yet, is shown both: a newcomer
//! doesn't know yet which kind it will add, and seeing both, each labelled with the projects it pays for, answers
//! "is my open source project free?" before it's added. The web app and the MCP server show the same (`usage`).

use crate::domain::credits::OPEN_SOURCE_POOL;
use crate::notify::render::n as fmt_int;

/// The quotas to show, in order: `plan`, `open_source`, or both.
#[must_use]
pub fn shown(open_source_projects: i64, plan_projects: i64, pool_used: i64, plan_used: i64) -> Vec<&'static str> {
    match (open_source_projects > 0, plan_projects > 0) {
        (true, false) if pool_used < OPEN_SOURCE_POOL && plan_used == 0 => vec!["open_source"],
        (true, false) => vec!["open_source", "plan"],
        (false, true) if pool_used == 0 => vec!["plan"],
        _ => vec!["plan", "open_source"],
    }
}

/// The projects that draw on the plan: every live project that isn't open source (verified, public, not withdrawn).
///
/// # Errors
/// On a database error.
pub async fn plan_projects(organization_id: i64) -> laravel::Result<i64> {
    Ok(laravel::db::query!(
        "SELECT COUNT(*) FROM projects WHERE organization_id = {organization_id} AND deleted_at IS NULL \
           AND NOT (open_source AND public AND NOT open_source_withdrawn)"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

fn projects(count: i64, kind: &str) -> String {
    match count {
        0 => format!("{kind} projects"),
        1 => format!("{kind} projects (1 now)"),
        n => format!("{kind} projects ({n} now)"),
    }
}

/// One sentence per quota shown, in the same order and words as the web app: which projects draw on it, and this
/// month's credits.
#[must_use]
pub fn summary(quotas: &[&str], u: &Quota) -> String {
    let pool = format!(
        "{} use the open source pool first: {} of {} credits this month{}.",
        projects(u.open_source_projects, "Open source"),
        fmt_int(u.pool_used),
        fmt_int(OPEN_SOURCE_POOL),
        if u.pool_used >= OPEN_SOURCE_POOL { ", used up, so they now use the plan's credits" } else { "" },
    );
    let allowance =
        if u.unlimited { "no limit".to_string() } else { format!("{} credits", fmt_int(u.included_credits)) };
    let plan = format!(
        "{} use the {} plan: {} of {allowance} this month.",
        if u.plan_projects == 0 && u.open_source_projects > 0 {
            "Open source projects past the pool".to_string()
        } else {
            projects(u.plan_projects, "Private")
        },
        u.plan_name,
        fmt_int(u.plan_used),
    );
    quotas.iter().map(|q| if *q == "plan" { plan.as_str() } else { pool.as_str() }).collect::<Vec<_>>().join(" ")
}

/// What `summary` reads.
pub struct Quota<'a> {
    pub plan_name: &'a str,
    pub unlimited: bool,
    pub included_credits: i64,
    pub plan_used: i64,
    pub plan_projects: i64,
    pub pool_used: i64,
    pub open_source_projects: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_source_only_shows_the_pool_until_it_runs_out() {
        assert_eq!(shown(2, 0, 12_000, 0), ["open_source"]);
        assert_eq!(shown(2, 0, OPEN_SOURCE_POOL, 300), ["open_source", "plan"]);
    }

    #[test]
    fn private_only_shows_the_plan_unless_the_pool_was_used_this_month() {
        assert_eq!(shown(0, 3, 0, 4_000), ["plan"]);
        assert_eq!(shown(0, 3, 500, 4_000), ["plan", "open_source"]);
    }

    #[test]
    fn both_kinds_and_newcomers_show_both() {
        assert_eq!(shown(1, 1, 0, 0), ["plan", "open_source"]);
        assert_eq!(shown(0, 0, 0, 0), ["plan", "open_source"]);
    }

    #[test]
    fn the_summary_names_which_projects_draw_on_which() {
        let u = Quota {
            plan_name: "Free",
            unlimited: false,
            included_credits: 25_000,
            plan_used: 3_000,
            plan_projects: 1,
            pool_used: 12_000,
            open_source_projects: 2,
        };
        assert_eq!(
            summary(&["plan", "open_source"], &u),
            "Private projects (1 now) use the Free plan: 3,000 of 25,000 credits this month. Open source projects \
             (2 now) use the open source pool first: 12,000 of 1,000,000 credits this month."
        );
    }
}
