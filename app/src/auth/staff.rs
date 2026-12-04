//! Staff pages on the auth and emails side (sc-8900), ported from today's server: the latest sign-ups and the
//! waitlist, every email VisualCI sends rendered with sample data, and failed emails to retry or dismiss. Anyone who
//! isn't staff gets a 404.

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::me::summary;
use crate::config::HostUrls;
use crate::models::User;
use crate::notify::{About, DeliverEmails, render, render::samples};

pub fn routes(route: &mut Router) {
    route.get("/api/ui/staff/signups", signups);
    route.get("/api/ui/staff/emails", emails);
    route.post("/api/ui/staff/emails/{id}/resolve", resolve);
    route.get("/api/ui/staff/feedback", feedback);
}

fn staff_only(user: &User) -> laravel::Result<()> {
    if user.staff { Ok(()) } else { Err(laravel::abort(404)) }
}

const TIME: &str = "YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"";

/// `GET /api/ui/staff/signups`: the latest 100 people, newest first, with how they heard about VisualCI; and the
/// waitlist: how many are on it, how many have signed up since, and its latest 20 entries.
pub async fn signups(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    staff_only(&user)?;
    let rows = db::query!(
        "SELECT name, email, heard_about_source, heard_about_detail, \
           to_char(created_at AT TIME ZONE 'UTC', {TIME}) AS created_at, \
           (SELECT login FROM identities WHERE user_id = users.id ORDER BY id LIMIT 1) AS login \
         FROM users ORDER BY id DESC LIMIT 100"
    )
    .select()
    .await?;
    let mut list = Vec::new();
    for r in rows {
        let (source, detail): (Option<String>, Option<String>) =
            (r.try_get("heard_about_source")?, r.try_get("heard_about_detail")?);
        list.push(json!({
            "name": r.try_get::<String>("name")?, "email": r.try_get::<String>("email")?,
            "login": r.try_get::<Option<String>>("login")?, "created_at": r.try_get::<String>("created_at")?,
            "heard_about": summary(source.as_deref(), detail.as_deref()),
        }));
    }
    let waitlist = waitlist(20, None, None).await?;
    Ok(Json(json!({ "signups": list, "waitlist": waitlist })))
}

/// The waitlist (people who signed in while sign-ups were closed), for staff: `total` people on it,
/// `signed_up_since` of them who have an account now, and `entries`, newest first: at most `limit` (1 to 1000), only
/// those who have (`Some(true)`) or haven't (`Some(false)`) signed up when asked, and only those whose login, name or
/// email matches `pattern` (a lowercase `LIKE` pattern) when given. Each entry has its login, name, email, source,
/// created_at, signed_up and signed_up_at (their account's creation). Someone has signed up when sign-in would find
/// them now: the forge account is linked to a user, or a user has their email address. The staff page and the admin
/// MCP server's `list_waitlist` read it.
///
/// # Errors
/// On a database error.
pub async fn waitlist(limit: i64, signed_up: Option<bool>, pattern: Option<String>) -> laravel::Result<Value> {
    let limit = limit.clamp(1, 1000);
    let text = db::query!(
        "WITH m AS ( \
           SELECT w.id, w.login, w.name, w.email, w.source, w.created_at, s.user_id, s.signed_up_at \
           FROM waitlist w LEFT JOIN LATERAL ( \
             SELECT user_id, signed_up_at FROM ( \
               SELECT 1 AS rank, u.id AS user_id, u.created_at AS signed_up_at \
               FROM identities i JOIN users u ON u.id = i.user_id \
               WHERE i.forge = w.forge AND i.site = w.site AND i.forge_user_id = w.forge_user_id \
               UNION ALL \
               SELECT 2, u.id, u.created_at FROM users u \
               WHERE w.email IS NOT NULL AND lower(u.email) = lower(w.email) \
             ) found ORDER BY rank LIMIT 1 \
           ) s ON true), \
         page AS ( \
           SELECT * FROM m \
           WHERE ({signed_up}::BOOLEAN IS NULL OR (user_id IS NOT NULL) = {signed_up}) \
             AND ({pattern}::TEXT IS NULL OR lower(login) LIKE {pattern} OR lower(name) LIKE {pattern} \
               OR lower(email) LIKE {pattern}) \
           ORDER BY created_at DESC, id DESC LIMIT {limit}) \
         SELECT json_build_object( \
           'total', (SELECT count(*) FROM m), \
           'signed_up_since', (SELECT count(*) FROM m WHERE user_id IS NOT NULL), \
           'entries', COALESCE((SELECT json_agg(json_build_object('login', login, 'name', name, 'email', email, \
               'source', source, 'created_at', to_char(created_at AT TIME ZONE 'UTC', {TIME}), \
               'signed_up', user_id IS NOT NULL, \
               'signed_up_at', to_char(signed_up_at AT TIME ZONE 'UTC', {TIME})) \
             ORDER BY created_at DESC, id DESC) FROM page), '[]'))::text"
    )
    .scalar::<String>()
    .await?
    .ok_or_else(|| laravel::Error::msg("the waitlist query returned no row"))?;
    Ok(serde_json::from_str(&text)?)
}

/// `GET /api/ui/staff/emails`: every email rendered with sample data (for Acme), and the failed ones nobody has
/// retried or dismissed yet, newest first.
pub async fn emails(
    Authenticated(user): Authenticated<User>,
    app: laravel::config::Section<HostUrls>,
) -> laravel::Result<Json<Value>> {
    staff_only(&user)?;
    let about = About { org_name: "Acme", org_slug: "acme", app_url: app.app_url() };
    let list: Vec<Value> = samples()
        .into_iter()
        .map(|(label, kind)| {
            let r = render(&kind, &about);
            json!({
                "label": label, "kind": kind.name(), "subject": r.subject, "text": r.text, "html": r.html,
                "can_turn_off": kind.preference().is_some(),
            })
        })
        .collect();
    let rows = db::query!(
        "SELECT e.id, e.kind, e.recipient, e.attempts, e.last_error, o.slug AS org, \
           to_char(e.created_at AT TIME ZONE 'UTC', {TIME}) AS created_at, \
           to_char(e.updated_at AT TIME ZONE 'UTC', {TIME}) AS failed_at \
         FROM emails e LEFT JOIN organizations o ON o.id = e.organization_id \
         WHERE e.state = 'failed' AND e.dismissed_at IS NULL ORDER BY e.id DESC LIMIT 100"
    )
    .select()
    .await?;
    let mut failed = Vec::new();
    for r in rows {
        failed.push(json!({
            "id": r.try_get::<i64>("id")?, "kind": r.try_get::<String>("kind")?,
            "recipient": r.try_get::<String>("recipient")?, "org": r.try_get::<Option<String>>("org")?,
            "attempts": r.try_get::<i32>("attempts")?, "last_error": r.try_get::<Option<String>>("last_error")?,
            "created_at": r.try_get::<String>("created_at")?, "failed_at": r.try_get::<String>("failed_at")?,
        }));
    }
    Ok(Json(json!({ "emails": list, "failed": failed })))
}

#[laravel::input]
#[validate(authenticated)]
pub struct ResolveInput {
    /// `retry` or `dismiss`.
    #[validate(required)]
    action: String,
}

/// `POST /api/ui/staff/emails/{id}/resolve`: retry a failed email (sent again from scratch) or dismiss it. Either way
/// it stops counting in `/status`'s `emails_failed_unresolved`. 404 when there's no such failed, undismissed email.
pub async fn resolve(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<i64>,
    Valid(p): Valid<ResolveInput>,
) -> laravel::Result<Json<Value>> {
    staff_only(&user)?;
    let action = match p.action.as_str() {
        "retry" => Resolve::Retry,
        "dismiss" => Resolve::Dismiss,
        _ => return Err(laravel::abort_with(422, "action is retry or dismiss")),
    };
    let done = resolve_failed(id, action).await?;
    if !done {
        return Err(laravel::abort(404));
    }
    tracing::info!(email_id = id, action = %p.action, staff = user.id, "staff resolved a failed email");
    Ok(Json(json!({ "id": id })))
}

/// What staff do with a failed email: send it again from scratch, or dismiss it as handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Resolve {
    Retry,
    Dismiss,
}

/// Retry (back to pending, its attempts reset, and the delivery job queued) or dismiss a failed email nobody has
/// dismissed yet. Either way it stops counting in `/status`'s `emails_failed_unresolved`. `false` when there's no
/// such email.
///
/// # Errors
/// On a database or queue error.
pub async fn resolve_failed(id: i64, action: Resolve) -> laravel::Result<bool> {
    let done: Option<i64> = match action {
        Resolve::Retry => {
            db::query!(
                "UPDATE emails SET state = 'pending', attempts = 0, claimed_at = NULL, updated_at = now() \
                 WHERE id = {id} AND state = 'failed' AND dismissed_at IS NULL RETURNING id"
            )
            .scalar()
            .await?
        }
        Resolve::Dismiss => {
            db::query!(
                "UPDATE emails SET dismissed_at = now(), updated_at = now() \
                 WHERE id = {id} AND state = 'failed' AND dismissed_at IS NULL RETURNING id"
            )
            .scalar()
            .await?
        }
    };
    if done.is_some() && action == Resolve::Retry {
        DeliverEmails.dispatch().await?;
    }
    Ok(done.is_some())
}

#[laravel::query]
pub struct FeedbackQuery {
    /// The next page: feedback older than this ID.
    before: Option<i64>,
}

/// `GET /api/ui/staff/feedback`: customers' feedback, newest first, 100 at a time (`?before=<id>` for the next
/// page), with who sent it and whether someone handled it.
pub async fn feedback(
    Authenticated(user): Authenticated<User>,
    Query(q): Query<FeedbackQuery>,
) -> laravel::Result<Json<Value>> {
    staff_only(&user)?;
    let items = feedback_page(q.before, 100, false).await?;
    Ok(Json(json!({ "feedback": items })))
}

/// Customers' feedback for staff, newest first: at most `limit` (1 to 100) older than `before`, only the unhandled
/// ones when asked, each with who sent it and whether someone handled it. The staff page and the admin MCP server's
/// `list_feedback` and `get_feedback` read it.
///
/// # Errors
/// On a database error.
pub async fn feedback_page(before: Option<i64>, limit: i64, unhandled: bool) -> laravel::Result<Vec<Value>> {
    let limit = limit.clamp(1, 100);
    let rows = db::query!(
        "SELECT json_build_object('id', f.id, 'pid', f.pid::text, 'title', f.title, 'kind', f.kind, \
           'description', f.description, 'impact', f.impact, 'task', f.task, 'tool', f.tool, 'error', f.error, \
           'suggestion', f.suggestion, 'session', f.session, 'channel', f.channel, 'client', f.client, \
           'request_ids', f.request_ids, 'agent', f.agent, \
           'user', CASE WHEN u.id IS NULL THEN NULL ELSE json_build_object('email', u.email, 'name', u.name) END, \
           'project', CASE WHEN p.id IS NULL THEN NULL ELSE o.slug || '/' || p.slug END, \
           'created_at', to_char(f.created_at AT TIME ZONE 'UTC', {TIME}), \
           'notified_at', to_char(f.notified_at AT TIME ZONE 'UTC', {TIME}), \
           'handled_at', to_char(f.handled_at AT TIME ZONE 'UTC', {TIME}), \
           'handled_by', h.email, 'handled_note', f.handled_note)::text AS j \
         FROM feedback f LEFT JOIN users u ON u.id = f.user_id LEFT JOIN users h ON h.id = f.handled_by \
           LEFT JOIN projects p ON p.id = f.project_id LEFT JOIN organizations o ON o.id = p.organization_id \
         WHERE ({before}::bigint IS NULL OR f.id < {before}) AND (NOT {unhandled} OR f.handled_at IS NULL) \
         ORDER BY f.id DESC LIMIT {limit}"
    )
    .select()
    .await?;
    rows.iter().map(|r| Ok(serde_json::from_str::<Value>(&r.try_get::<String>("j")?)?)).collect()
}
