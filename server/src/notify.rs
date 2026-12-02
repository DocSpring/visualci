//! Transactional emails (sc-8629). Each email is rendered from a [`Kind`], recorded in the `emails` outbox under a
//! `dedupe_key` that names the event and its period (so a threshold emails once a month, an invoice once), and sent
//! through Postmark in the background. A failed send stays pending and is retried by `builds:expire` every ten minutes;
//! `/status` reports the oldest unsent email. Billing emails go to an organization's billing email, or else its admins;
//! security emails go to the person concerned. People can turn off low-credit warnings and receipt-style emails
//! (Account, Notifications); security, billing problems and running out can't be. Stripe sends receipts, failed
//! payments and expiring cards itself (its dashboard settings), so those aren't here.

use loco_rs::prelude::*;
use sea_orm::{ConnectionTrait, DbBackend, Statement};

use crate::{
    email,
    models::{
        _entities::{organizations as org_entity, users},
        organizations::{self, CREDIT_PACK},
    },
    settings::Settings,
};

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
    Invited {
        inviter: String,
        role: String,
    },
    AddedToOrg {
        role: String,
    },
    RemovedFromOrg,
    /// `client` is how the CLI names itself: `visualci CLI on ada-laptop`.
    DeviceSignIn {
        client: String,
        at: String,
    },
    TokenCreated {
        name: String,
        project: Option<String>,
    },
}

impl Kind {
    /// The name the outbox, the admin MCP and the staff page use.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::CreditsLow { .. } => "credits_low",
            Self::OutOfCredits { .. } => "out_of_credits",
            Self::PackBought { .. } => "pack_bought",
            Self::AutoBuyPaused(_) => "auto_buy_paused",
            Self::PlanChanged { .. } => "plan_changed",
            Self::OpenSourceLost { .. } => "open_source_lost",
            Self::MadePrivate { .. } => "made_private",
            Self::RepositoryMoved { .. } => "repository_moved",
            Self::Welcome { .. } => "welcome",
            Self::Invited { .. } => "invited",
            Self::AddedToOrg { .. } => "added_to_org",
            Self::RemovedFromOrg => "removed_from_org",
            Self::DeviceSignIn { .. } => "device_sign_in",
            Self::TokenCreated { .. } => "token_created",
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

/// The email's HTML: its paragraphs and one button, in a plain single column.
fn html(paragraphs: &[String], button: (&str, &str)) -> String {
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
    format!(
        "<!doctype html><html><body style=\"margin:0;padding:24px;background:#f8fafc\">\
         <div style=\"max-width:560px;margin:0 auto;padding:32px;background:#ffffff;border:1px solid #e2e8f0;\
         border-radius:8px;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif\">\
         <p style=\"margin:0 0 24px;font-size:15px;font-weight:600;color:#0f172a\">VisualCI</p>{body}\
         <p style=\"margin:24px 0 0\"><a href=\"{url}\" style=\"display:inline-block;padding:10px 16px;\
         background:#2563eb;color:#ffffff;border-radius:6px;font-size:14px;font-weight:600;text-decoration:none\">\
         {label}</a></p></div>\
         <p style=\"max-width:560px;margin:16px auto 0;font-size:12px;color:#64748b;\
         font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif\">\
         Questions? Reply to this email.</p></body></html>",
        url = escape(button.1),
        label = escape(button.0),
    )
}

fn text(paragraphs: &[String], button: (&str, &str)) -> String {
    let lines: Vec<&str> = paragraphs.iter().map(|p| p.strip_prefix(COPY).unwrap_or(p)).collect();
    let mut out = lines.join("\n\n");
    out.push_str(&format!("\n\n{}: {}\n\nQuestions? Reply to this email.\n", button.0, button.1));
    out
}

/// Render an email.
#[must_use]
pub fn render(kind: &Kind, about: &About<'_>) -> Rendered {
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
        Kind::OutOfCredits { plan, renews, packs } => (
            format!("{org} is out of VisualCI credits"),
            vec![
                format!(
                    "{org} has used this month's credits on the {plan} plan and has no pack credits left. New builds \
                     fail with an \"out of credits\" error instead of being compared, until the credits renew on {renews}."
                ),
                if *packs {
                    "Buy a credit pack, or turn on automatic packs, on the billing page.".to_string()
                } else {
                    "Team includes 1,000,000 credits a month. Upgrade on the billing page.".to_string()
                },
            ],
            ("Open billing".into(), billing),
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
        Kind::DeviceSignIn { client, at } => (
            "The VisualCI CLI signed in as you".to_string(),
            vec![
                format!("{client} signed in to your VisualCI account at {at}."),
                "If that wasn't you, revoke it on your account page.".to_string(),
            ],
            ("Account".into(), format!("{}/account", about.app_url)),
        ),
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
    };
    let button = (button.0.as_str(), button.1.as_str());
    Rendered { text: text(&paragraphs, button), html: html(&paragraphs, button), subject }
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

/// Who gets an email.
pub enum To<'a> {
    /// The organization's billing email, or else its admins (each one's preferences apply).
    Billing(&'a organizations::Model),
    /// One person.
    User(&'a users::Model),
    /// The organization's admins (each one's preferences apply).
    Admins(&'a organizations::Model),
}

/// Queue an email and send it in the background. See [`queue_db`].
///
/// # Errors
/// On a database error.
pub async fn queue(
    ctx: &AppContext,
    kind: &Kind,
    to: To<'_>,
    org: Option<&organizations::Model>,
    dedupe_key: &str,
) -> Result<usize> {
    let queued = queue_db(&ctx.db, kind, to, org.map(|o| o.id), dedupe_key).await?;
    if queued > 0 {
        deliver_soon(ctx);
    }
    Ok(queued)
}

/// Record an email in the outbox, once per `dedupe_key` and recipient, for the next delivery (`deliver_soon`, or
/// `builds:expire` within ten minutes). It's rendered when it's sent. Returns how many were queued: 0 when it was
/// already queued, or everyone it would go to turned it off.
///
/// # Errors
/// On a database error.
pub async fn queue_db(
    db: &impl ConnectionTrait,
    kind: &Kind,
    to: To<'_>,
    org_id: Option<i64>,
    dedupe_key: &str,
) -> Result<usize> {
    let org_id = match &to {
        To::Billing(o) | To::Admins(o) => Some(o.id),
        To::User(_) => org_id,
    };
    let recipients: Vec<(String, Option<i64>)> = match to {
        To::User(u) => vec![(u.email.clone(), Some(u.id))],
        To::Billing(o) => match o.billing_email.as_deref().filter(|e| !e.trim().is_empty()) {
            Some(e) => vec![(e.trim().to_string(), None)],
            None => admins(db, o.id, kind.preference()).await?,
        },
        To::Admins(o) => admins(db, o.id, kind.preference()).await?,
    };
    let data = serde_json::to_value(kind).map_err(|e| Error::string(&e.to_string()))?;
    let mut queued = 0;
    for (address, user_id) in recipients {
        let done = db
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "INSERT INTO emails (kind, dedupe_key, organization_id, user_id, recipient, data) \
                 VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (dedupe_key) DO NOTHING",
                [
                    kind.name().into(),
                    format!("{dedupe_key}:{address}").into(),
                    org_id.into(),
                    user_id.into(),
                    address.into(),
                    data.clone().into(),
                ],
            ))
            .await?;
        queued += usize::try_from(done.rows_affected()).unwrap_or(0);
    }
    Ok(queued)
}

/// Someone joined an organization (`role`) or left it (`None`): tell them. Called where memberships change, which have
/// only the database; the next delivery sends it.
///
/// # Errors
/// On a database error.
pub async fn member_changed(db: &impl ConnectionTrait, org_id: i64, user_id: i64, role: Option<&str>) -> Result<()> {
    let Some(user) = users::Entity::find_by_id(user_id).one(db).await? else { return Ok(()) };
    let kind = match role {
        Some(role) => Kind::AddedToOrg { role: role.to_string() },
        None => Kind::RemovedFromOrg,
    };
    let key = format!("{}:{org_id}:{user_id}:{}", kind.name(), chrono::Utc::now().timestamp_millis());
    queue_db(db, &kind, To::User(&user), Some(org_id), &key).await?;
    Ok(())
}

/// An invitation by email to someone who hasn't signed up: tell them. (Someone already signed up joins at once and
/// gets the joined email; a GitHub login has no address to send to.)
///
/// # Errors
/// On a database error.
pub async fn invited(
    ctx: &AppContext,
    org: &organizations::Model,
    inviter: &users::Model,
    invitation: &crate::models::_entities::invitations::Model,
) -> Result<()> {
    // To the account it's for when there is one (an invitation by login names no address), else the address.
    let account = match invitation.for_user_id {
        Some(id) => users::Entity::find_by_id(id).one(&ctx.db).await?,
        None => None,
    };
    let Some(address) = account.as_ref().map(|u| u.email.as_str()).or(invitation.email.as_deref()) else {
        return Ok(());
    };
    let kind = Kind::Invited { inviter: inviter.name.clone(), role: invitation.role.clone() };
    let key = format!("invited:{}", invitation.id);
    let data = serde_json::to_value(&kind).map_err(|e| Error::string(&e.to_string()))?;
    ctx.db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "INSERT INTO emails (kind, dedupe_key, organization_id, recipient, data) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (dedupe_key) DO NOTHING",
            [kind.name().into(), key.into(), org.id.into(), address.into(), data.into()],
        ))
        .await?;
    deliver_soon(ctx);
    Ok(())
}

/// A security notice to a person: a CLI signed in as them, or a token was created.
///
/// # Errors
/// On a database error.
pub async fn security(db: &impl ConnectionTrait, user_id: i64, kind: &Kind, org_id: Option<i64>) -> Result<()> {
    let Some(user) = users::Entity::find_by_id(user_id).one(db).await? else { return Ok(()) };
    let key = format!("{}:{user_id}:{}", kind.name(), chrono::Utc::now().timestamp_millis());
    queue_db(db, kind, To::User(&user), org_id, &key).await?;
    Ok(())
}

/// Now, as the security emails say it: `1 December 2026, 09:41 UTC`.
#[must_use]
pub fn now_text() -> String {
    chrono::Utc::now().format("%-d %B %Y, %H:%M UTC").to_string()
}

/// The organization's admins who haven't turned this email off.
async fn admins(
    db: &impl ConnectionTrait,
    org_id: i64,
    preference: Option<Preference>,
) -> Result<Vec<(String, Option<i64>)>> {
    let column = match preference {
        Some(Preference::LowCredits) => "AND u.email_low_credits",
        Some(Preference::Receipts) => "AND u.email_receipts",
        None => "",
    };
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "SELECT u.id, u.email FROM memberships m JOIN users u ON u.id = m.user_id \
                 WHERE m.organization_id = $1 AND m.role = 'admin' {column} ORDER BY u.id"
            ),
            [org_id.into()],
        ))
        .await?;
    rows.iter().map(|r| Ok((r.try_get::<String>("", "email")?, Some(r.try_get::<i64>("", "id")?)))).collect()
}

/// Send what's pending in the background.
pub fn deliver_soon(ctx: &AppContext) {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        if let Err(e) = deliver_pending(&ctx).await {
            tracing::warn!(error = %e, "sending emails");
        }
    });
}

/// Send pending emails, up to 50. Each is claimed first, so two runs never send one twice; a failure leaves it pending
/// for the next run, and after five attempts it's marked failed. Without email settings nothing is sent. Returns how
/// many were sent.
///
/// # Errors
/// On a database error.
pub async fn deliver_pending(ctx: &AppContext) -> Result<usize> {
    let settings = Settings::from_context(ctx)?;
    let Some(email_settings) = settings.email.as_ref() else { return Ok(0) };
    let db = &ctx.db;
    let rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Postgres,
            "UPDATE emails SET claimed_at = now(), attempts = attempts + 1 WHERE id IN ( \
               SELECT id FROM emails WHERE state = 'pending' \
                 AND (claimed_at IS NULL OR claimed_at < now() - interval '5 minutes') \
               ORDER BY id LIMIT 50 FOR UPDATE SKIP LOCKED) \
             RETURNING id, recipient, data, organization_id, attempts"
                .to_string(),
        ))
        .await?;
    let mut sent = 0;
    for r in rows {
        let id: i64 = r.try_get("", "id")?;
        let to: String = r.try_get("", "recipient")?;
        let attempts: i32 = r.try_get("", "attempts")?;
        let org_id: Option<i64> = r.try_get("", "organization_id")?;
        let org = match org_id {
            Some(id) => org_entity::Entity::find_by_id(id).one(db).await?,
            None => None,
        };
        let data: serde_json::Value = r.try_get("", "data")?;
        let Ok(kind) = serde_json::from_value::<Kind>(data) else {
            db.execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE emails SET state = 'failed', last_error = 'unreadable data', updated_at = now() WHERE id = $1",
                [id.into()],
            ))
            .await?;
            continue;
        };
        let about = About {
            org_name: org.as_ref().map_or("", |o| o.name.as_str()),
            org_slug: org.as_ref().map_or("", |o| o.slug.as_str()),
            app_url: settings.app_url(),
        };
        let rendered = render(&kind, &about);
        let message = email::Message { to: &to, subject: &rendered.subject, text: &rendered.text, reply_to: None };
        match email::send_with_html(email_settings, &message, Some(&rendered.html)).await {
            Ok(()) => {
                db.execute_raw(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE emails SET state = 'sent', sent_at = now(), claimed_at = NULL, last_error = NULL, \
                     subject = $2, text_body = $3, html_body = $4, updated_at = now() WHERE id = $1",
                    [id.into(), rendered.subject.into(), rendered.text.into(), rendered.html.into()],
                ))
                .await?;
                sent += 1;
            }
            Err(e) => {
                let state = if attempts >= 5 { "failed" } else { "pending" };
                db.execute_raw(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE emails SET state = $2, claimed_at = NULL, last_error = $3, updated_at = now() WHERE id = $1",
                    [id.into(), state.into(), e.to_string().into()],
                ))
                .await?;
                tracing::warn!(email_id = id, error = %e, "an email wasn't sent");
            }
        }
    }
    Ok(sent)
}

/// What staff do with a failed email: send it again (five more attempts), or dismiss it as handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Resolve {
    Retry,
    Dismiss,
}

/// Retry or dismiss a failed email. `false` when there's no failed, undismissed email with that id. Either way it
/// stops counting in `/status`'s `emails_failed_unresolved`.
///
/// # Errors
/// On a database error.
pub async fn resolve(db: &impl ConnectionTrait, id: i64, action: Resolve) -> Result<bool> {
    let sql = match action {
        Resolve::Retry => {
            "UPDATE emails SET state = 'pending', attempts = 0, claimed_at = NULL, updated_at = now() \
             WHERE id = $1 AND state = 'failed' AND dismissed_at IS NULL"
        }
        Resolve::Dismiss => {
            "UPDATE emails SET dismissed_at = now(), updated_at = now() \
             WHERE id = $1 AND state = 'failed' AND dismissed_at IS NULL"
        }
    };
    let done = db.execute_raw(Statement::from_sql_and_values(DbBackend::Postgres, sql, [id.into()])).await?;
    Ok(done.rows_affected() > 0)
}

/// Failed emails nobody has retried or dismissed yet, newest first (at most 100).
///
/// # Errors
/// On a database error.
pub async fn failed_unresolved(db: &impl ConnectionTrait) -> Result<Vec<serde_json::Value>> {
    let rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT e.id, e.kind, e.recipient, e.attempts, e.last_error, o.slug AS org, \
               e.created_at, e.updated_at AS failed_at \
             FROM emails e LEFT JOIN organizations o ON o.id = e.organization_id \
             WHERE e.state = 'failed' AND e.dismissed_at IS NULL ORDER BY e.id DESC LIMIT 100"
                .to_string(),
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(serde_json::json!({
                "id": r.try_get::<i64>("", "id")?,
                "kind": r.try_get::<String>("", "kind")?,
                "recipient": r.try_get::<String>("", "recipient")?,
                "org": r.try_get::<Option<String>>("", "org")?,
                "attempts": r.try_get::<i32>("", "attempts")?,
                "last_error": r.try_get::<Option<String>>("", "last_error")?,
                "created_at": r.try_get::<DateTimeWithTimeZone>("", "created_at")?.to_rfc3339(),
                "failed_at": r.try_get::<DateTimeWithTimeZone>("", "failed_at")?.to_rfc3339(),
            }))
        })
        .collect()
}

/// How long the oldest unsent email has waited, for `/status`.
///
/// # Errors
/// On a database error.
pub async fn oldest_unsent_seconds(db: &impl ConnectionTrait) -> Result<i64> {
    let row = db
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT COALESCE(EXTRACT(EPOCH FROM now() - MIN(created_at)), 0)::BIGINT AS s FROM emails \
             WHERE state = 'pending'"
                .to_string(),
        ))
        .await?;
    Ok(row.map(|r| r.try_get::<i64>("", "s")).transpose()?.unwrap_or(0))
}

/// The month an email's period belongs to (`2026-12`), for dedupe keys.
#[must_use]
pub fn month_key() -> String {
    organizations::month_start().format("%Y-%m").to_string()
}

/// When this month's credits renew, as a date (`1 January 2027`).
#[must_use]
pub fn renews_on() -> String {
    organizations::month_start()
        .checked_add_months(chrono::Months::new(1))
        .map_or_else(String::new, |d| d.format("%-d %B %Y").to_string())
}

/// After a build spends credits: warn at 80% and 95% of the plan's credits and of the open source pool, once each a
/// month. A failure is logged, never fails the build.
pub async fn after_spend(ctx: &AppContext, org_id: i64) {
    if let Err(e) = credits_low(ctx, org_id).await {
        tracing::warn!(org_id, error = %e, "low-credit email");
    }
}

async fn credits_low(ctx: &AppContext, org_id: i64) -> Result<()> {
    let org = organizations::Model::find_by_id(&ctx.db, org_id).await?;
    let usage = org.usage(&ctx.db).await?;
    let plan = org.plan();
    let renews = renews_on();
    let month = month_key();
    if !plan.unlimited {
        let total = plan.included_credits;
        let used = usage["credits_this_month"].as_i64().unwrap_or(0);
        let next = if plan.credit_packs && org.auto_reload_packs > 0 && org.reloads_paused_at.is_none() {
            format!(
                "When they run out, VisualCI buys a pack of {} credits for {} with the default card, up to {} packs this \
                 month.",
                n(CREDIT_PACK.credits),
                money(CREDIT_PACK.price_cents),
                org.auto_reload_packs
            )
        } else if plan.credit_packs {
            "When they and any pack credits run out, builds stop being compared. Buy a pack, or turn on automatic packs, \
             on the billing page."
                .to_string()
        } else {
            "When they run out, builds aren't compared until the credits renew. Team includes 1,000,000 credits a month."
                .to_string()
        };
        threshold(ctx, &org, false, used, total, &renews, &next, &month).await?;
    }
    let pool_total = usage["open_source"]["pool"].as_i64().unwrap_or(0);
    let pool_used = usage["open_source"]["used"].as_i64().unwrap_or(0);
    if pool_used > 0 {
        let next = "When they run out, open source projects use the plan's credits.".to_string();
        threshold(ctx, &org, true, pool_used, pool_total, &renews, &next, &month).await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn threshold(
    ctx: &AppContext,
    org: &org_entity::Model,
    pool: bool,
    used: i64,
    total: i64,
    renews: &str,
    next: &str,
    month: &str,
) -> Result<()> {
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
    let key = format!("credits_low:{}:{}:{month}:{percent}", org.id, if pool { "pool" } else { "plan" });
    queue(ctx, &kind, To::Billing(org), None, &key).await?;
    Ok(())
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
        ("Invitation", Kind::Invited { inviter: "Grace Hopper".into(), role: "member".into() }),
        ("Added to an organization", Kind::AddedToOrg { role: "admin".into() }),
        ("Removed from an organization", Kind::RemovedFromOrg),
        ("CLI signed in", Kind::DeviceSignIn {
            client: "visualci CLI on ada-laptop".into(),
            at: "1 December 2026, 09:41 UTC".into(),
        }),
        ("Personal token created", Kind::TokenCreated { name: "Claude Code".into(), project: None }),
        ("Project token created", Kind::TokenCreated { name: "GitHub Actions".into(), project: Some("web".into()) }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABOUT: About<'static> = About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.com" };

    #[test]
    fn every_template_has_a_subject_a_link_and_both_bodies() {
        for (label, kind) in samples() {
            let r = render(&kind, &ABOUT);
            assert!(!r.subject.is_empty(), "{label}");
            assert!(r.text.contains("https://"), "{label}: a link in the text");
            assert!(r.html.contains("<a href=\"https://"), "{label}: a button in the HTML");
            assert!(!r.text.contains("{org}") && !r.html.contains("{org}"), "{label}: no placeholders left");
        }
    }

    #[test]
    fn the_texts_read_as_written() {
        let all: String = samples()
            .iter()
            .map(|(label, kind)| {
                let r = render(kind, &ABOUT);
                format!("## {label}\nSubject: {}\n\n{}\n", r.subject, r.text)
            })
            .collect();
        insta::assert_snapshot!("email_texts", all);
    }

    /// With `VISUALCI_EMAIL_SNAPSHOTS=<dir>` (VisualCI's own CI), every email as HTML and text, for its visual job.
    #[test]
    fn writes_the_emails_for_visualcis_own_review() {
        let Ok(dir) = std::env::var("VISUALCI_EMAIL_SNAPSHOTS") else { return };
        let dir = std::path::Path::new(&dir);
        std::fs::create_dir_all(dir).unwrap();
        for (_, kind) in samples() {
            let r = render(&kind, &ABOUT);
            let name = format!("{}-{}", kind.name(), slug(&r.subject));
            std::fs::write(dir.join(format!("{name}.html")), &r.html).unwrap();
            std::fs::write(dir.join(format!("{name}.txt")), format!("Subject: {}\n\n{}", r.subject, r.text)).unwrap();
        }
    }

    fn slug(s: &str) -> String {
        let s: String = s.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        s.split('-').filter(|p| !p.is_empty()).take(6).collect::<Vec<_>>().join("-")
    }

    #[test]
    fn numbers_and_articles() {
        assert_eq!(n(1_000_000), "1,000,000");
        assert_eq!(n(25_000), "25,000");
        assert_eq!(n(950), "950");
        assert_eq!(money(1500), "$15");
        assert_eq!(article("admin"), "an admin");
        assert_eq!(article("member"), "a member");
    }
}
