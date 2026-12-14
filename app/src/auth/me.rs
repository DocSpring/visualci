//! The signed-in person's own page (sc-8900, the auth side), ported from today's server: `GET /api/ui/me` (who they
//! are, their organizations, their pending invitations, their email choices), turning low-credit and receipt emails
//! and review reminders on or off, an organization's billing email, and "How did you hear about VisualCI?". Also the
//! team's email about each new sign-up, which waits for that answer.

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use serde_json::{Value, json};

use super::Role;
use super::invitations;
use crate::config::{HostUrls, Team};
use crate::models::User;
use crate::notify::{self, Kind, To};

pub fn routes(route: &mut Router) {
    route.get("/api/ui/me", me);
    route.patch("/api/ui/me/notifications", update_notifications);
    route.post("/api/ui/me/mail-hold/send-again", send_again);
    route.post("/api/ui/me/heard-about", heard_about);
    route.post("/api/ui/requests", create_request);
    route.put("/api/ui/orgs/{org}/billing-email", update_billing_email);
}

/// An answer to "How did you hear about VisualCI?". The keys are stored, so a label can change but a key can't.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Choice {
    pub key: &'static str,
    /// On the card.
    pub label: &'static str,
    /// On /staff and in the admin tools: "AI assistant: Claude".
    pub short_label: &'static str,
    /// The text box's label, for the answers that have one.
    pub detail_label: Option<&'static str>,
}

pub const DETAIL_MAX: usize = 255;

pub const OPTIONS: &[Choice] = &[
    Choice {
        key: "search",
        label: "Search engine",
        short_label: "Search",
        detail_label: Some("What did you search for?"),
    },
    Choice {
        key: "ai_assistant",
        label: "AI Assistant (ChatGPT, Claude, etc.)",
        short_label: "AI assistant",
        detail_label: Some("Which one?"),
    },
    Choice { key: "colleague", label: "Colleague or friend", short_label: "Colleague or friend", detail_label: None },
    Choice {
        key: "article",
        label: "Blog post or article",
        short_label: "Blog post or article",
        detail_label: Some("Which one?"),
    },
    Choice {
        key: "social",
        label: "Social media (X, LinkedIn, Reddit, etc.)",
        short_label: "Social media",
        detail_label: Some("Which one?"),
    },
    Choice {
        key: "directory",
        label: "Directory (MCP, software, etc.)",
        short_label: "Directory",
        detail_label: Some("Which one?"),
    },
    Choice { key: "github", label: "GitHub", short_label: "GitHub", detail_label: None },
    Choice { key: "other", label: "Other", short_label: "Other", detail_label: Some("Where did you hear about us?") },
];

/// What's stored: a key we offer (else nothing) and its detail as one clean line of at most 255 characters. An answer
/// we don't offer is dropped, never refused.
#[must_use]
pub fn clean(source: Option<&str>, detail: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(option) = source.and_then(|s| OPTIONS.iter().find(|o| o.key == s)) else { return (None, None) };
    let detail = detail
        .map(|d| d.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>())
        .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
        .map(|d| d.chars().take(DETAIL_MAX).collect::<String>())
        .filter(|d| !d.is_empty() && option.detail_label.is_some());
    (Some(option.key.to_string()), detail)
}

/// "AI assistant: Claude", or `None` when there's no answer.
#[must_use]
pub fn summary(source: Option<&str>, detail: Option<&str>) -> Option<String> {
    let source = source.filter(|s| !s.is_empty())?;
    let label = OPTIONS.iter().find(|o| o.key == source).map_or(source, |o| o.short_label);
    Some(match detail.filter(|d| !d.is_empty()) {
        Some(d) => format!("{label}: {d}"),
        None => label.to_string(),
    })
}

/// `GET /api/ui/me`.
pub async fn me(
    Authenticated(user): Authenticated<User>,
    social: laravel::config::Section<laravel::config::social::Social>,
) -> laravel::Result<Json<Value>> {
    let user_id = user.id;
    let row = db::query!(
        "SELECT staff, heard_about_pending, email_low_credits, email_receipts, email_review_waiting, \
           COALESCE((SELECT json_agg(json_build_object('forge', forge, 'login', login) ORDER BY id) \
             FROM identities WHERE user_id = {user_id}), '[]'::json)::text AS identities, \
           COALESCE((SELECT json_agg(json_build_object('slug', o.slug, 'name', o.name, 'role', m.role, 'plan', o.plan, \
               'open_source_only', EXISTS (SELECT 1 FROM projects p WHERE p.organization_id = o.id \
                 AND p.deleted_at IS NULL) AND NOT EXISTS (SELECT 1 FROM projects p WHERE p.organization_id = o.id \
                 AND p.deleted_at IS NULL AND NOT (p.open_source AND p.public AND NOT p.open_source_withdrawn))) \
             ORDER BY o.name) FROM memberships m JOIN organizations o ON o.id = m.organization_id \
             WHERE m.user_id = {user_id}), '[]'::json)::text AS organizations \
         FROM users WHERE id = {user_id}"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(401))?;
    let identities: Value = serde_json::from_str(&row.try_get::<String>("identities")?).unwrap_or_default();
    let mut organizations: Value = serde_json::from_str(&row.try_get::<String>("organizations")?).unwrap_or_default();
    // Each organization's plan, by name (OrgsPage's list), and whether all its projects are open source: the list then
    // names the open source pool, as the organization's page does (domain::quotas). Its credits are the organization's own read
    // (`/api/ui/orgs/{org}`): reading them here took several queries per organization on every page load (sc-11292).
    if let Some(list) = organizations.as_array_mut() {
        for org in list.iter_mut().filter_map(Value::as_object_mut) {
            let plan = crate::billing::plan_by_id(org.get("plan").and_then(Value::as_str).unwrap_or_default());
            org.insert("plan".into(), json!({ "id": plan.id, "name": plan.name }));
        }
    }
    // Whether the account menu links to cigen's pass store: only for someone whose owners hold passes there
    let cigen_owners = crate::domain::cigen_account::owners(user_id).await?;
    let cigen_passes = crate::domain::cigen_account::any_passes(&cigen_owners).await?;
    Ok(Json(json!({
        "user": {
            "name": user.name, "email": user.email, "avatar_url": user.avatar_url,
            "login": identities.get(0).and_then(|i| i.get("login")).cloned(), "identities": identities,
        },
        "forges": crate::auth::sign_in::forges(&social),
        "organizations": organizations,
        "invitations": invitations::pending_for(&user).await?,
        "staff": row.try_get::<bool>("staff")?,
        "cigen_passes": cigen_passes,
        // Ask "How did you hear about VisualCI?" (once, after sign-up), with these choices.
        "heard_about_pending": row.try_get::<bool>("heard_about_pending")?,
        "heard_about_options": OPTIONS,
        // Emails people can turn off; security emails, billing problems and running out of credits always go.
        "notifications": {
            "low_credits": row.try_get::<bool>("email_low_credits")?,
            "receipts": row.try_get::<bool>("email_receipts")?,
            "review_waiting": row.try_get::<bool>("email_review_waiting")?,
        },
        // Mail to the person's address bounced or was paused (`notify::bounces`): what happened, with "Send again".
        "mail_hold": crate::notify::bounces::for_account(&user.email).await?,
    })))
}

/// `POST /api/ui/me/mail-hold/send-again`: email the person's address again after it bounced or was paused. 422 when
/// Postmark won't, with its reason.
pub async fn send_again(
    Authenticated(user): Authenticated<User>,
    postmark: laravel::config::Section<crate::config::Postmark>,
) -> laravel::Result<Json<Value>> {
    match crate::notify::bounces::send_again(&user.email, &postmark).await? {
        Ok(()) => Ok(Json(json!({ "ok": true }))),
        Err(why) => Err(laravel::abort_with(422, why)),
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct NotificationsInput {
    low_credits: Option<bool>,
    receipts: Option<bool>,
    review_waiting: Option<bool>,
}

/// `PATCH /api/ui/me/notifications`: turn low-credit warnings, receipt-style emails or review reminders on or off for
/// yourself.
pub async fn update_notifications(
    Authenticated(user): Authenticated<User>,
    Valid(p): Valid<NotificationsInput>,
) -> laravel::Result<Json<Value>> {
    let (user_id, low_credits, receipts, review_waiting) = (user.id, p.low_credits, p.receipts, p.review_waiting);
    let row = db::query!(
        "UPDATE users SET email_low_credits = COALESCE({low_credits}, email_low_credits), \
           email_receipts = COALESCE({receipts}, email_receipts), \
           email_review_waiting = COALESCE({review_waiting}, email_review_waiting), updated_at = now() \
         WHERE id = {user_id} RETURNING email_low_credits, email_receipts, email_review_waiting"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(401))?;
    Ok(Json(json!({
        "low_credits": row.try_get::<bool>("email_low_credits")?,
        "receipts": row.try_get::<bool>("email_receipts")?,
        "review_waiting": row.try_get::<bool>("email_review_waiting")?,
    })))
}

#[laravel::input]
#[validate(authenticated)]
pub struct HeardAboutInput {
    skip: Option<bool>,
    source: Option<Value>,
    detail: Option<Value>,
}

/// `POST /api/ui/me/heard-about`: an answer, or Skip. Either way it isn't asked again, and the team's email about
/// the sign-up, which waits for it, goes out.
pub async fn heard_about(
    Authenticated(user): Authenticated<User>,
    Valid(p): Valid<HeardAboutInput>,
) -> laravel::Result<Json<Value>> {
    let (source, detail) = if p.skip.unwrap_or(false) {
        (None, None)
    } else {
        clean(p.source.as_ref().and_then(Value::as_str), p.detail.as_ref().and_then(Value::as_str))
    };
    let user_id = user.id;
    db::query!(
        "UPDATE users SET heard_about_pending = false, \
           heard_about_source = COALESCE({source}, heard_about_source), \
           heard_about_detail = CASE WHEN {source}::text IS NULL THEN heard_about_detail ELSE {detail} END, \
           updated_at = now() WHERE id = {user_id}"
    )
    .update()
    .await?;
    NotifySignups.dispatch().await?;
    Ok(Json(json!({ "ok": true })))
}

#[laravel::input]
#[validate(authenticated)]
pub struct BillingEmailInput {
    /// Empty sends billing emails to the admins again.
    #[validate(max_length(320))]
    billing_email: Option<String>,
}

/// `PUT /api/ui/orgs/{org}/billing-email` (admins): where billing emails go instead of the admins.
pub async fn update_billing_email(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
    Valid(p): Valid<BillingEmailInput>,
) -> laravel::Result<Json<Value>> {
    let user_id = user.id;
    let row = db::query!(
        "SELECT o.id, m.role FROM organizations o \
         LEFT JOIN memberships m ON m.organization_id = o.id AND m.user_id = {user_id} WHERE o.id IN (SELECT id FROM organizations WHERE slug = {org} UNION ALL \
           SELECT organization_id FROM previous_organization_slugs WHERE slug = {org})"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    let org_id: i64 = row.try_get("id")?;
    match row.try_get::<Option<String>>("role")?.as_deref().and_then(Role::parse) {
        Some(Role::Admin) => {}
        Some(_) => return Err(laravel::abort_with(403, "only admins can change the billing email")),
        None => return Err(laravel::abort(404)),
    }
    let change = super::orgs::Change {
        billing_email: Some(p.billing_email.unwrap_or_default()),
        changed_by: Some(user.name.clone()),
        ..Default::default()
    };
    let org = super::orgs::change(org_id, change).await?;
    Ok(Json(json!({ "billing_email": org.billing_email })))
}

/// How long after sign-up the team's email waits for "How did you hear".
pub const WAIT_MINUTES: i64 = 10;

/// The team's email's text: who, how they signed up and heard about VisualCI, their organizations, and anything they
/// asked for.
#[must_use]
pub fn signup_text(
    who: &str,
    signup_via: Option<&str>,
    heard: &str,
    orgs: &[String],
    requests: &[String],
    app_url: &str,
) -> String {
    let mut lines = vec![
        format!("New sign-up: {who}"),
        // Accounts made before sc-12727 have none, and nothing fills it in for them
        format!("Signed up with: {}", signup_via.unwrap_or("not recorded")),
        format!("Heard about VisualCI from: {heard}"),
    ];
    for org in orgs {
        lines.push(format!("Organization: {app_url}/{org}"));
    }
    if requests.is_empty() {
        lines.push("They haven't asked for anything yet.".to_string());
    } else {
        lines.push(String::new());
        lines.push("What they need from VisualCI:".to_string());
        for r in requests {
            lines.push(String::new());
            lines.push(r.clone());
        }
    }
    lines.push(String::new());
    lines.push(format!("All sign-ups: {app_url}/staff. Replying to this email reaches them."));
    lines.join("\n")
}

/// Queue the team's email about every sign-up that's ready (answered or skipped, or past the wait), up to 20 a run.
/// The outbox sends it (with retries, and its own heartbeat); the dedupe key makes a second run's copy a no-op.
/// Returns how many were queued.
///
/// # Errors
/// On a database error.
pub async fn queue_signups(team: &Team, app_url: &str) -> laravel::Result<usize> {
    let wait = WAIT_MINUTES;
    let ready = db::query!(
        "SELECT id, name, email, signup_via, heard_about_pending, heard_about_source, heard_about_detail, \
           (SELECT login FROM identities WHERE user_id = users.id ORDER BY id LIMIT 1) AS login \
         FROM users WHERE signup_notified_at IS NULL \
           AND (NOT heard_about_pending OR created_at < now() - make_interval(mins => {wait}::int)) \
         ORDER BY id LIMIT 20"
    )
    .select()
    .await?;
    let app_url = app_url.trim_end_matches('/');
    let mut queued = 0;
    for u in ready {
        let id: i64 = u.try_get("id")?;
        let (name, email): (String, String) = (u.try_get("name")?, u.try_get("email")?);
        let login: Option<String> = u.try_get("login")?;
        let source: Option<String> = u.try_get("heard_about_source")?;
        let detail: Option<String> = u.try_get("heard_about_detail")?;
        let heard = match summary(source.as_deref(), detail.as_deref()) {
            Some(s) => s,
            None if u.try_get::<bool>("heard_about_pending")? => "not answered yet".to_string(),
            None => "skipped".to_string(),
        };
        let orgs: Vec<String> = db::query!(
            "SELECT o.slug FROM memberships m JOIN organizations o ON o.id = m.organization_id \
             WHERE m.user_id = {id} ORDER BY o.id"
        )
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("slug"))
        .collect::<Result<_, _>>()?;
        let requests: Vec<String> =
            db::query!("SELECT description FROM feedback WHERE user_id = {id} AND kind = 'request' ORDER BY id")
                .select()
                .await?
                .iter()
                .map(|r| r.try_get("description"))
                .collect::<Result<_, _>>()?;
        let who = match &login {
            Some(l) => format!("{name} (@{l}) <{email}>"),
            None => format!("{name} <{email}>"),
        };
        let signup_via: Option<String> = u.try_get("signup_via")?;
        let text = signup_text(&who, signup_via.as_deref(), &heard, &orgs, &requests, app_url);
        let subject = format!("New VisualCI sign-up: {}", login.as_deref().unwrap_or(&name));
        let kind = Kind::NewSignup { subject, text, reply_to: email };
        notify::queue(&kind, To::Address(team.email.clone()), None, &format!("new_signup:{id}")).await?;
        db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {id}").update().await?;
        queued += 1;
    }
    Ok(queued)
}

/// How long a ready sign-up may wait before the heartbeat fails: the schedule runs every minute.
pub const STALE_MINUTES: i64 = 30;

/// Queue the team's sign-up emails; pushes `VISUALCI_SIGNUPS_HEARTBEAT`, failing when one ready sign-up has waited
/// more than half an hour (the job stopped running, or keeps failing).
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct NotifySignups;

#[job]
impl NotifySignups {
    async fn handle(
        self,
        team: laravel::config::Section<Team>,
        app: laravel::config::Section<HostUrls>,
    ) -> laravel::Result<()> {
        let result = queue_signups(&team, app.app_url()).await;
        let stale = WAIT_MINUTES + STALE_MINUTES;
        let waiting = db::query!(
            "SELECT count(*) FROM users WHERE signup_notified_at IS NULL \
             AND created_at < now() - make_interval(mins => {stale}::int)"
        )
        .scalar::<i64>()
        .await;
        // A database that can't answer fails the heartbeat too.
        let health = match (&result, waiting) {
            (Err(e), _) => Err(e.to_string()),
            (Ok(_), Err(e)) => Err(e.to_string()),
            (Ok(_), Ok(Some(n))) if n > 0 => {
                Err(format!("{n} sign-ups waited over {stale} minutes for the team's email"))
            }
            _ => Ok(()),
        };
        crate::heartbeat::push(crate::heartbeat::Heartbeat::SignUps, health).await;
        result.map(|_| ())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(NotifySignups).every_minute().without_overlapping().blocking();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_cleaned_and_summarised() {
        assert_eq!(
            clean(Some("ai_assistant"), Some("  Claude\n ")),
            (Some("ai_assistant".into()), Some("Claude".into()))
        );
        assert_eq!(clean(Some("colleague"), Some("Bob")), (Some("colleague".into()), None));
        assert_eq!(clean(Some("made-up"), Some("x")), (None, None));
        assert_eq!(summary(Some("ai_assistant"), Some("Claude")).as_deref(), Some("AI assistant: Claude"));
        assert_eq!(summary(None, None), None);
    }

    #[test]
    fn the_team_email_says_who_how_and_what_they_asked_for() {
        let text = signup_text(
            "Ada (@ada) <ada@example.com>",
            Some("GitHub, from an MCP client's sign-in"),
            "AI assistant: Claude",
            &["ada".into()],
            &["Buildkite with Cypress".into()],
            "https://app.visualci.com",
        );
        assert!(text.contains("New sign-up: Ada (@ada) <ada@example.com>"), "{text}");
        assert!(text.contains("Signed up with: GitHub, from an MCP client's sign-in"));
        let before = signup_text("Ada", None, "", &[], &[], "https://app.visualci.com");
        assert!(before.contains("Signed up with: not recorded"), "{before}");
        assert!(text.contains("Heard about VisualCI from: AI assistant: Claude"));
        assert!(text.contains("Organization: https://app.visualci.com/ada"));
        assert!(text.contains("Buildkite with Cypress"));
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct RequestInput {
    text: Option<String>,
}

/// `POST /api/ui/requests`, "What do you need from VisualCI?": kept as feedback of kind `request`, which emails the
/// team; they reply by email, to the address it returns.
pub async fn create_request(
    Authenticated(user): Authenticated<User>,
    Valid(p): Valid<RequestInput>,
) -> laravel::Result<Json<Value>> {
    use crate::domain::feedback::{self, FeedbackError, Report, Sender};
    let text = p.text.as_deref().unwrap_or_default().trim();
    if text.is_empty() {
        return Err(laravel::abort_with(422, "write what you need"));
    }
    let mut title: String = text.lines().next().unwrap_or(text).chars().take(120).collect();
    if title.chars().count() < 3 {
        title = format!("Request: {title}");
    }
    let report = Report {
        title: Some(title),
        kind: Some("request".into()),
        description: Some(text.chars().take(4000).collect()),
        source: Some("user".into()),
        ..Default::default()
    };
    let sender = Sender {
        user_id: Some(user.id),
        project_id: None,
        account: format!("user:{}", user.id),
        channel: "web",
        client: None,
    };
    match feedback::record(sender, report).await {
        Ok(_) => Ok(Json(json!({ "ok": true, "email": user.email }))),
        Err(FeedbackError::Invalid(m) | FeedbackError::RateLimited(m)) => Err(laravel::abort_with(422, m)),
        Err(FeedbackError::Server(e)) => Err(e),
    }
}
