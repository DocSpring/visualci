//! Every email template with sample data ([`samples`]), for the staff preview page and the snapshot tests.

use super::{Kind, Paused, WaitingBuild};

/// Every template with sample data, for the staff preview page and the snapshot tests.
#[must_use]
pub fn samples() -> Vec<(&'static str, Kind)> {
    let renews = "1 January 2027".to_string();
    vec![
        ("Credits low (80%)", Kind::CreditsLow {
            pool: false,
            percent: 80,
            left: 200_000,
            total: 1_000_000,
            renews: renews.clone(),
            next: "When they run out, VisualCI buys a pack of 500,000 credits for $15 with the default card, up to 4 \
                   packs this month."
                .into(),
        }),
        ("Credits low (95%, Free)", Kind::CreditsLow {
            pool: false,
            percent: 95,
            left: 1_250,
            total: 25_000,
            renews: renews.clone(),
            next: "When they run out, builds aren't compared until the credits renew. Team includes 1,000,000 credits a month."
                .into(),
        }),
        ("Open source credits low (80%)", Kind::CreditsLow {
            pool: true,
            percent: 80,
            left: 200_000,
            total: 1_000_000,
            renews: renews.clone(),
            next: "When they run out, open source projects use the plan's credits.".into(),
        }),
        ("Extra credits ending", Kind::CreditOverrideEnding {
            label: "Open source sponsorship".into(),
            credits: 3_000_000,
            until: "1 June 2027".into(),
            plan: "Free".into(),
            plan_credits: 25_000,
        }),
        ("Out of credits (Free)", Kind::OutOfCredits { plan: "Free".into(), renews: renews.clone(), packs: false }),
        ("Out of credits (Team)", Kind::OutOfCredits { plan: "Team".into(), renews, packs: true }),
        ("Pack bought", Kind::PackBought {
            packs_this_month: 1,
            limit: 4,
            invoice_url: Some("https://invoice.stripe.com/i/acct_test/sample".into()),
        }),
        ("Automatic packs paused (declined)", Kind::AutoBuyPaused(Paused::Declined("your card has insufficient funds".into()))),
        ("Automatic packs paused (limit)", Kind::AutoBuyPaused(Paused::LimitReached(4))),
        ("Plan changed", Kind::PlanChanged { from: "Free".into(), to: "Team".into() }),
        ("Open source status lost", Kind::OpenSourceLost {
            project: "widgets".into(),
            reason: "Its licence (BUSL-1.1) isn't OSI-approved.".into(),
        }),
        ("Project made private", Kind::MadePrivate { project: "widgets".into() }),
        (
            "Repository moved",
            Kind::RepositoryMoved {
                project: "widgets".into(),
                repository: "acme/widgets".into(),
                to_org: "Acme".into(),
                by: "Grace Hopper".into(),
            },
        ),
        (
            "GitLab access token expiring",
            Kind::ForgeTokenExpiring {
                project: "widgets".into(),
                repository: "acme/widgets".into(),
                expires_on: "2027-06-01".into(),
                days: 14,
            },
        ),
        ("Welcome", Kind::Welcome { name: "Ada".into() }),
        ("First build waiting (one project)", Kind::FirstBuildWaiting { projects: vec!["widgets".into()], more: 0 }),
        ("First build waiting (several)", Kind::FirstBuildWaiting {
            projects: vec!["web".into(), "api".into(), "docs".into()],
            more: 0,
        }),
        ("Invitation", Kind::Invited { inviter: "Grace Hopper".into(), role: "member".into() }),
        ("Added to an organization", Kind::AddedToOrg { role: "admin".into() }),
        ("Removed from an organization", Kind::RemovedFromOrg),
        ("Can't approve in a project", Kind::ApprovalChanged {
            project: "widgets".into(),
            can_review: false,
            by: "Grace Hopper".into(),
            who: "alice, bob, carol".into(),
        }),
        ("Can approve in a project again", Kind::ApprovalChanged {
            project: "widgets".into(),
            can_review: true,
            by: "Grace Hopper".into(),
            who: String::new(),
        }),
        ("Review waiting (pull request)", Kind::ReviewWaiting {
            project: "web".into(),
            build_number: 128,
            branch: "checkout-button".into(),
            pr_number: Some(42),
            changes: 3,
            since: "11 December 2026 at 14:05 UTC".into(),
            more: vec![],
        }),
        ("Review waiting (branch)", Kind::ReviewWaiting {
            project: "web".into(),
            build_number: 129,
            branch: "main".into(),
            pr_number: None,
            changes: 1,
            since: "11 December 2026 at 14:05 UTC".into(),
            more: vec![],
        }),
        ("Reviews waiting (several builds)", Kind::ReviewWaiting {
            project: "web".into(),
            build_number: 131,
            branch: "main".into(),
            pr_number: None,
            changes: 30,
            since: "12 December 2026 at 09:12 UTC".into(),
            more: vec![
                WaitingBuild {
                    project: "web".into(),
                    build_number: 130,
                    branch: "search-filters".into(),
                    pr_number: Some(44),
                    changes: 12,
                    since: "12 December 2026 at 08:40 UTC".into(),
                },
                WaitingBuild {
                    project: "docs".into(),
                    build_number: 57,
                    branch: "pricing-table".into(),
                    pr_number: Some(9),
                    changes: 2,
                    since: "11 December 2026 at 22:15 UTC".into(),
                },
            ],
        }),
        ("CLI signed in", Kind::DeviceSignIn {
            client: "visualci CLI on ada-laptop".into(),
            at: "1 December 2026, 09:41 UTC".into(),
        }),
        ("Personal token created", Kind::TokenCreated { name: "Claude Code".into(), project: None }),
        ("Project token created", Kind::TokenCreated { name: "GitHub Actions".into(), project: Some("web".into()) }),
        ("Billing email changed", Kind::BillingEmailChanged {
            from: None,
            to: Some("billing@acme.com".into()),
            by: "Grace Hopper".into(),
        }),
    ]
}
