//! What each email VisualCI sends says (ported as is from today's server, sc-8900): every [`Kind`], rendered to a
//! subject, plain text and HTML ([`render`]). The outbox and delivery are in `notify::outbox`.

use crate::billing::CREDIT_PACK;

/// Why automatic packs stopped.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum Paused {
    Declined(String),
    LimitReached(i32),
}

/// Every email VisualCI sends to customers, with what it says.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    /// 80% or 95% of the plan's credits (or of the open source pool) used this month.
    CreditsLow {
        pool: bool,
        percent: u8,
        left: i64,
        total: i64,
        renews: String,
        next: String,
    },
    /// A week before a staff override of the monthly credits ends (`domain::credit_overrides`): back to the plan's.
    CreditOverrideEnding {
        label: String,
        credits: i64,
        until: String,
        plan: String,
        plan_credits: i64,
    },
    /// The plan's credits and packs are used up: builds fail with "out of credits".
    OutOfCredits {
        plan: String,
        renews: String,
        packs: bool,
    },
    /// Automatic packs bought one.
    PackBought {
        packs_this_month: i64,
        limit: i32,
        invoice_url: Option<String>,
    },
    AutoBuyPaused(Paused),
    PlanChanged {
        from: String,
        to: String,
    },
    OpenSourceLost {
        project: String,
        reason: String,
    },
    /// A public project's repository went private (or it was unlinked), so VisualCI made the project private.
    MadePrivate {
        project: String,
    },
    /// A maintainer of the repository moved its link to their own organization: one organization per repository.
    RepositoryMoved {
        project: String,
        repository: String,
        to_org: String,
        by: String,
    },
    Welcome {
        name: String,
    },
    /// An organization's first project is a day old and none of its projects has had a build (`first_build`): the next
    /// step, once. `projects`: the first few by slug, and how many `more`.
    FirstBuildWaiting {
        projects: Vec<String>,
        more: i64,
    },
    Invited {
        inviter: String,
        role: String,
    },
    AddedToOrg {
        role: String,
    },
    RemovedFromOrg,
    /// An admin changed who reviews in a project, and with it whether this person can (sc-10232). `who` is who can
    /// approve there now.
    ApprovalChanged {
        project: String,
        can_review: bool,
        by: String,
        who: String,
    },
    /// `client` is how the CLI names itself: `visualci CLI on ada-laptop`.
    DeviceSignIn {
        client: String,
        at: String,
    },
    TokenCreated {
        name: String,
        project: Option<String>,
    },
    /// An admin changed where the organization's billing emails go. To its admins and to the old and new addresses, so
    /// a stolen admin token can't move invoices quietly. `None` is the admins.
    BillingEmailChanged {
        from: Option<String>,
        to: Option<String>,
        by: String,
    },
    /// To the team (`VISUALCI_TEAM_EMAIL`): someone signed up. Plain text; replying reaches them.
    NewSignup {
        subject: String,
        text: String,
        reply_to: String,
    },
}

impl Kind {
    /// The name the outbox, the admin MCP and the staff page use.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::CreditsLow { .. } => "credits_low",
            Self::CreditOverrideEnding { .. } => "credit_override_ending",
            Self::OutOfCredits { .. } => "out_of_credits",
            Self::PackBought { .. } => "pack_bought",
            Self::AutoBuyPaused(_) => "auto_buy_paused",
            Self::PlanChanged { .. } => "plan_changed",
            Self::OpenSourceLost { .. } => "open_source_lost",
            Self::MadePrivate { .. } => "made_private",
            Self::RepositoryMoved { .. } => "repository_moved",
            Self::Welcome { .. } => "welcome",
            Self::FirstBuildWaiting { .. } => "first_build_waiting",
            Self::Invited { .. } => "invited",
            Self::AddedToOrg { .. } => "added_to_org",
            Self::RemovedFromOrg => "removed_from_org",
            Self::ApprovalChanged { .. } => "approval_changed",
            Self::DeviceSignIn { .. } => "device_sign_in",
            Self::TokenCreated { .. } => "token_created",
            Self::BillingEmailChanged { .. } => "billing_email_changed",
            Self::NewSignup { .. } => "new_signup",
        }
    }

    /// Where a reply goes when it isn't VisualCI's support address.
    #[must_use]
    pub fn reply_to(&self) -> Option<&str> {
        match self {
            Self::NewSignup { reply_to, .. } => Some(reply_to),
            _ => None,
        }
    }

    /// Which preference can turn it off, if any.
    #[must_use]
    pub const fn preference(&self) -> Option<Preference> {
        match self {
            Self::CreditsLow { .. } => Some(Preference::LowCredits),
            Self::PackBought { .. } | Self::PlanChanged { .. } => Some(Preference::Receipts),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preference {
    LowCredits,
    Receipts,
}

/// An email ready to send.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Rendered {
    pub subject: String,
    pub text: String,
    pub html: String,
}

/// What an email is about: the organization (by name and slug) when it has one.
#[derive(Debug, Clone)]
pub struct About<'a> {
    pub org_name: &'a str,
    pub org_slug: &'a str,
    pub app_url: &'a str,
}

fn n(v: i64) -> String {
    let s = v.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if v < 0 { format!("-{out}") } else { out }
}

fn money(cents: i64) -> String {
    if cents % 100 == 0 { format!("${}", cents / 100) } else { format!("${}.{:02}", cents / 100, cents % 100) }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// A paragraph that starts with this is a line to copy: monospace in a box in the HTML, on its own line in the text.
const COPY: &str = "copy:";

/// The one-line setup prompt for a coding agent, as the app shows it.
pub const AGENT_PROMPT: &str = "Fetch https://visualci.com/install.md and follow it";

/// The email's HTML: its paragraphs and one button, in a plain single column, and with `footer` the "Questions? Reply
/// to this email." line under it.
fn html(paragraphs: &[String], button: (&str, &str), footer: bool) -> String {
    let body: String = paragraphs
        .iter()
        .map(|p| match p.strip_prefix(COPY) {
            Some(line) => format!(
                "<pre style=\"margin:0 0 16px;padding:12px 14px;background:#f1f5f9;border:1px solid #e2e8f0;\
                 border-radius:6px;font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:14px;\
                 line-height:1.4;color:#0f172a;white-space:pre-wrap;word-break:break-word\">{}</pre>",
                escape(line)
            ),
            None => {
                format!("<p style=\"margin:0 0 16px;font-size:15px;line-height:1.5;color:#1f2937\">{}</p>", escape(p))
            }
        })
        .collect();
    let footer = if footer {
        "<p style=\"max-width:560px;margin:16px auto 0;font-size:12px;color:#64748b;\
         font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif\">Questions? Reply to this email.</p>"
    } else {
        ""
    };
    format!(
        "<!doctype html><html><body style=\"margin:0;padding:24px;background:#f8fafc\">\
         <div style=\"max-width:560px;margin:0 auto;padding:32px;background:#ffffff;border:1px solid #e2e8f0;\
         border-radius:8px;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif\">\
         <p style=\"margin:0 0 24px;font-size:15px;font-weight:600;color:#0f172a\">VisualCI</p>{body}\
         <p style=\"margin:24px 0 0\"><a href=\"{url}\" style=\"display:inline-block;padding:10px 16px;\
         background:#2563eb;color:#ffffff;border-radius:6px;font-size:14px;font-weight:600;text-decoration:none\">\
         {label}</a></p></div>{footer}</body></html>",
        url = escape(button.1),
        label = escape(button.0),
    )
}

fn text(paragraphs: &[String], button: (&str, &str), footer: bool) -> String {
    let lines: Vec<&str> = paragraphs.iter().map(|p| p.strip_prefix(COPY).unwrap_or(p)).collect();
    let mut out = lines.join("\n\n");
    out.push_str(&format!("\n\n{}: {}\n", button.0, button.1));
    if footer {
        out.push_str("\nQuestions? Reply to this email.\n");
    }
    out
}

/// Render an email.
#[must_use]
pub fn render(kind: &Kind, about: &About<'_>) -> Rendered {
    if let Kind::NewSignup { subject, text, .. } = kind {
        let html = format!("<pre style=\"font: 14px/1.5 sans-serif; white-space: pre-wrap\">{}</pre>", escape(text));
        return Rendered { subject: subject.clone(), text: text.clone(), html };
    }
    // The credit override's reminder already asks for a reply in its body
    let footer = !matches!(kind, Kind::CreditOverrideEnding { .. });
    let org = about.org_name;
    let billing = format!("{}/{}/billing", about.app_url, about.org_slug);
    let (subject, paragraphs, button): (String, Vec<String>, (String, String)) = match kind {
        Kind::CreditsLow { pool, percent, left, total, renews, next } => {
            let what = if *pool { "open source credits" } else { "credits" };
            (
                format!("{org} has used {percent}% of this month's VisualCI {what}"),
                vec![
                    format!("{org} has {} of its {} {what} left this month. They renew on {renews}.", n(*left), n(*total)),
                    next.clone(),
                ],
                ("Open billing".into(), billing),
            )
        }
        Kind::CreditOverrideEnding { label, credits, until, plan, plan_credits } => (
            format!("{org}'s extra VisualCI credits run until {until}"),
            vec![
                format!(
                    "{org} has {} credits a month from VisualCI ({label}) until {until}. After that it's back to the {plan} \
                     plan's {} credits a month.",
                    n(*credits),
                    n(*plan_credits)
                ),
                "If you still need more, reply to this email and tell us about your project. Otherwise there's nothing \
                 to do."
                    .to_string(),
            ],
            ("Open billing".into(), billing),
        ),
        Kind::OutOfCredits { plan, renews, packs } => (
            format!("{org} is out of VisualCI credits"),
            vec![
                format!(
                    "{org} has used this month's credits on the {plan} plan and has no pack credits left. New builds \
                     fail with an \"out of credits\" error instead of being compared, until the credits renew on {renews}."
                ),
                if *packs {
                    format!(
                        "A pack of {} credits costs {} and doesn't expire. Automatic packs, on the billing page, buy \
                         one when credits run low, up to a monthly limit you choose.",
                        n(CREDIT_PACK.credits),
                        money(CREDIT_PACK.price_cents)
                    )
                } else {
                    "Team includes 1,000,000 credits a month. Upgrade on the billing page.".to_string()
                },
            ],
            // One click from the email to Stripe's checkout for a pack (the billing page starts it for an admin).
            if *packs {
                ("Buy a credit pack".into(), format!("{billing}?buy=pack"))
            } else {
                ("Upgrade to Team".into(), billing)
            },
        ),
        Kind::PackBought { packs_this_month, limit, invoice_url } => (
            format!("VisualCI bought a credit pack for {org}"),
            vec![
                format!(
                    "Credits were running low, so VisualCI bought a pack of {} credits for {} with {org}'s default card.",
                    n(CREDIT_PACK.credits),
                    money(CREDIT_PACK.price_cents)
                ),
                format!("That's {packs_this_month} of the {limit} automatic packs allowed this month."),
            ],
            match invoice_url {
                Some(url) => ("View the invoice".into(), url.clone()),
                None => ("Open billing".into(), billing),
            },
        ),
        Kind::AutoBuyPaused(Paused::Declined(reason)) => (
            format!("A VisualCI credit pack for {org} was declined"),
            vec![
                format!("The card was declined ({reason}), so automatic credit packs are paused."),
                "Update the card on the Payment methods tab, then save the automatic pack limit on the Plan tab to \
                 turn them back on."
                    .to_string(),
            ],
            ("Payment methods".into(), format!("{billing}/payment-methods")),
        ),
        Kind::AutoBuyPaused(Paused::LimitReached(limit)) => (
            format!("{org} reached its limit of automatic credit packs"),
            vec![
                format!("VisualCI has bought {limit} credit packs this month, the limit you set, so it won't buy more."),
                "When the credits run out, builds stop being compared. Raise the limit or buy a pack on the billing page."
                    .to_string(),
            ],
            ("Open billing".into(), billing),
        ),
        Kind::PlanChanged { from, to } => (
            format!("{org} is now on the {to} plan"),
            vec![format!("{org} moved from the {from} plan to the {to} plan. The change applies now.")],
            ("Open billing".into(), billing),
        ),
        Kind::OpenSourceLost { project, reason } => (
            format!("{project} no longer uses VisualCI's open source credits"),
            vec![
                format!("{project} isn't an open source project any more: {}.", sentence_part(reason)),
                format!(
                    "Its builds use {org}'s plan credits from now on. If that's a mistake, fix the repository on \
                     GitHub: VisualCI checks again when GitHub says it changed, and once a day."
                ),
            ],
            ("Project settings".into(), format!("{}/{}/{project}?tab=settings", about.app_url, about.org_slug)),
        ),
        Kind::MadePrivate { project } => (
            format!("{project} is private now"),
            vec![
                format!(
                    "The repository for {project} isn't public any more, so VisualCI made the project private too: \
                     its builds, diffs and pull requests are no longer public."
                ),
                "If the repository is public again, an admin can make the project public in its settings.".to_string(),
            ],
            ("Project settings".into(), format!("{}/{}/{project}?tab=settings", about.app_url, about.org_slug)),
        ),
        Kind::RepositoryMoved { project, repository, to_org, by } => (
            format!("{repository} moved to another organization"),
            vec![
                format!(
                    "{by}, a maintainer of {repository}, linked it to their organization {to_org} on VisualCI. A \
                     repository belongs to one organization, so {project} isn't linked to it any more: its builds \
                     no longer post checks or comments there."
                ),
                format!(
                    "If that's wrong, a maintainer of {repository} can link it to {project} again from the project's \
                     settings, which moves it back."
                ),
            ],
            ("Project settings".into(), format!("{}/{}/{project}?tab=settings", about.app_url, about.org_slug)),
        ),
        Kind::Welcome { name } => (
            "Welcome to VisualCI".to_string(),
            vec![
                format!("Hi {name}, you're signed in to VisualCI."),
                "To set it up, paste this into your coding agent:".to_string(),
                format!("{COPY}{AGENT_PROMPT}"),
                "It connects VisualCI's MCP server and adds a VisualCI step to your CI.".to_string(),
            ],
            ("Open VisualCI".into(), format!("{}/{}", about.app_url, about.org_slug).trim_end_matches('/').to_string()),
        ),
        Kind::FirstBuildWaiting { projects, more } => {
            let names = super::first_build::listed(projects, *more);
            let (subject, linked, button) = match (projects.as_slice(), *more) {
                ([one], 0) => (
                    format!("Next step for {one}: a first build in CI"),
                    format!("You linked {one} to VisualCI, and it hasn't had a build yet."),
                    (format!("Open {one}"), format!("{}/{}/{one}", about.app_url, about.org_slug)),
                ),
                _ => (
                    format!("Next step for {org}: a first build in CI"),
                    format!("You linked {names} to VisualCI, and none of them has had a build yet."),
                    (format!("Open {org}"), format!("{}/{}", about.app_url, about.org_slug)),
                ),
            };
            (
                subject,
                vec![
                    format!(
                        "{linked} A build comes from your CI: each run sends the PDFs and screenshots your tests make, \
                         VisualCI shows you what changed since the last run you approved, and the first run sets that \
                         starting point."
                    ),
                    "The quickest way to set that up is to paste this into your coding agent:".to_string(),
                    format!("{COPY}{AGENT_PROMPT}"),
                    format!(
                        "It connects VisualCI's MCP server and adds a VisualCI step to your CI. To add the step by \
                         hand, {} page has a token and the snippet for your CI.",
                        if *more == 0 && projects.len() == 1 { "the project's" } else { "each project's" }
                    ),
                ],
                button,
            )
        }
        Kind::Invited { inviter, role } => (
            format!("{inviter} invited you to {org} on VisualCI"),
            vec![format!(
                "{inviter} invited you to join {org} on VisualCI as {}. Sign in with this email address, or with GitHub, \
                 and accept it there.",
                article(role)
            )],
            ("See the invitation".into(), about.app_url.to_string()),
        ),
        Kind::AddedToOrg { role } => (
            format!("You joined {org} on VisualCI"),
            vec![format!("You're now {} of {org} on VisualCI.", article(role))],
            (format!("Open {org}"), format!("{}/{}", about.app_url, about.org_slug)),
        ),
        Kind::RemovedFromOrg => (
            format!("You were removed from {org} on VisualCI"),
            vec![format!("You're no longer a member of {org} on VisualCI. Its admins can add you again.")],
            ("Open VisualCI".into(), about.app_url.to_string()),
        ),
        Kind::ApprovalChanged { project, can_review: true, by, .. } => (
            format!("You can approve in {}/{project} again", about.org_slug),
            vec![format!(
                "{by} changed who approves in {}/{project}: you can approve and reject its changes again.",
                about.org_slug
            )],
            (format!("Open {project}"), format!("{}/{}/{project}", about.app_url, about.org_slug)),
        ),
        Kind::ApprovalChanged { project, can_review: false, by, who } => (
            format!("You can't approve in {}/{project} any more", about.org_slug),
            vec![
                format!(
                    "{by} changed who approves in {}/{project}. You can still read its builds and comment, but \
                     approving and rejecting its changes is now for {who}.",
                    about.org_slug
                ),
                "If that's a mistake, ask an admin of the organization.".to_string(),
            ],
            (format!("Open {project}"), format!("{}/{}/{project}", about.app_url, about.org_slug)),
        ),
        Kind::DeviceSignIn { client, at } => (
            "The VisualCI CLI signed in as you".to_string(),
            vec![
                format!("{client} signed in to your VisualCI account at {at}."),
                "If that wasn't you, revoke it on your account page.".to_string(),
            ],
            ("Account".into(), format!("{}/account", about.app_url)),
        ),
        // Rendered as plain text above.
        Kind::NewSignup { subject, text, .. } => (subject.clone(), vec![text.clone()], (String::new(), String::new())),
        Kind::TokenCreated { name, project } => (
            format!("A new VisualCI token: {name}"),
            vec![
                match project {
                    Some(p) => format!("A project token named \"{name}\" was created for {}/{p}.", about.org_slug),
                    None => format!("A personal token named \"{name}\" was created for your VisualCI account."),
                },
                "If you didn't create it, delete it now.".to_string(),
            ],
            match project {
                Some(p) => ("Project tokens".into(), format!("{}/{}/{p}?tab=tokens", about.app_url, about.org_slug)),
                None => ("Account".into(), format!("{}/account", about.app_url)),
            },
        ),
        Kind::BillingEmailChanged { from, to, by } => {
            let place = |e: &Option<String>| e.clone().unwrap_or_else(|| "its admins".into());
            (
                format!("{org}'s billing email changed"),
                vec![
                    format!("{by} changed where {org}'s VisualCI billing emails and receipts go: from {} to {}.", place(from), place(to)),
                    "If you didn't expect this, change it back on the organization's settings page and check who its admins are.".to_string(),
                ],
                ("Settings".into(), format!("{}/{}/settings", about.app_url, about.org_slug)),
            )
        }
    };
    let button = (button.0.as_str(), button.1.as_str());
    Rendered { text: text(&paragraphs, button, footer), html: html(&paragraphs, button, footer), subject }
}

/// "Its repository is private." as part of a sentence: "its repository is private".
fn sentence_part(s: &str) -> String {
    let s = s.trim().trim_end_matches('.');
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_lowercase().chain(c).collect())
}

fn article(role: &str) -> String {
    let role = role.to_lowercase();
    if role.starts_with(['a', 'e', 'i', 'o', 'u']) { format!("an {role}") } else { format!("a {role}") }
}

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
