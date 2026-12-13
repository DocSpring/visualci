//! A project's outbound webhook: VisualCI posts its builds' events to one URL, signed with the project's secret, so a
//! team's own tools (a chat bot, an agent's event feed) hear that a build waits for review or has concluded, without
//! polling.
//!
//! - `build.waiting`: a build concluded with changes waiting for review (and again when its pull request reopens).
//! - `build.completed`: a build concluded or failed (timed out, out of credits), and again whenever its review state
//!   changes after that (approved, rejected, closed), with that state.
//!
//! Each delivery is a JSON body ([`payload`]) posted with `X-VisualCI-Event`, `X-VisualCI-Delivery` (its id, the same
//! on a retry) and `X-VisualCI-Signature-256: sha256=<hex>`, an HMAC-SHA256 of the body with the secret, as GitHub
//! signs its webhooks. A 2xx answer delivers it; anything else is tried again a few times (`jobs::project_webhooks`).
//! The URL must be `https://` on a public address: a host that resolves to a private, loopback or link-local address is
//! refused when it's set and again at every delivery (outside production, for local work and tests, anything goes).

use laravel::db;

use crate::models::{Build, Project};

/// The events a project's webhook gets.
pub const EVENTS: &[&str] = &["build.waiting", "build.completed"];
/// The shortest secret accepted.
const MIN_SECRET: usize = 16;

/// Whether `url` may be a project's webhook: `https://` with a host, at most 2,048 characters (outside production,
/// `http://` too). Its address is checked when it's posted to (`jobs::project_webhooks::public_address`).
///
/// # Errors
/// What's wrong with it, for the person setting it.
pub fn check_url(url: &str) -> Result<url::Url, String> {
    if url.len() > 2048 {
        return Err("the webhook URL is longer than 2,048 characters".into());
    }
    let parsed = url::Url::parse(url).map_err(|_| "the webhook URL isn't a URL".to_string())?;
    let local = !laravel::config().app.env.is_production();
    if parsed.scheme() != "https" && !(local && parsed.scheme() == "http") {
        return Err("the webhook URL must start with https://".into());
    }
    if parsed.host_str().is_none_or(str::is_empty) || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("the webhook URL needs a host, and no user name or password in it".into());
    }
    Ok(parsed)
}

/// A checked change to a project's webhook, ready to save ([`check`], then [`save`]).
#[derive(Debug)]
pub enum Change {
    /// Remove the webhook and its secret.
    Remove,
    /// A new URL and/or a new secret (sealed).
    Set { url: Option<String>, sealed: Option<String> },
}

/// Check a change to the project's webhook, before anything is saved: `url` empty removes it, secret and all; a new URL
/// needs a secret, given now or set before; `secret` alone replaces the secret. `None` when neither is given.
///
/// # Errors
/// `Ok(Err(why))` for a URL or secret that won't do; `Err` on an encryption error.
pub fn check(
    project: &Project,
    url: Option<&str>,
    secret: Option<&str>,
) -> laravel::Result<Result<Option<Change>, String>> {
    let url = url.map(str::trim);
    if url == Some("") {
        return Ok(Ok(Some(Change::Remove)));
    }
    if url.is_none() && secret.is_none() {
        return Ok(Ok(None));
    }
    // The secret as typed: spaces round it are part of it, as the receiver checks it
    let sealed = match secret {
        Some(s) if s.chars().count() < MIN_SECRET => {
            return Ok(Err(format!("the webhook secret must be at least {MIN_SECRET} characters")));
        }
        Some(s) if s.len() > 256 => return Ok(Err("the webhook secret is longer than 256 characters".into())),
        Some(s) => Some(laravel::crypt::encrypt_string(s).map_err(|e| laravel::Error::msg(e.to_string()))?),
        None => None,
    };
    let url = match url.map(check_url).transpose() {
        Ok(u) => u.map(|u| u.to_string()),
        Err(why) => return Ok(Err(why)),
    };
    if url.is_some() && sealed.is_none() && project.webhook_secret_enc.is_none() {
        return Ok(Err("a webhook needs a secret too: `webhook_secret`, at least 16 characters".into()));
    }
    if url.is_none() && project.webhook_url.is_none() {
        return Ok(Err("set the webhook's URL with its secret".into()));
    }
    Ok(Ok(Some(Change::Set { url, sealed })))
}

/// Save a change [`check`] passed.
///
/// # Errors
/// On a database error.
pub async fn save(project_id: i64, change: Change) -> laravel::Result<()> {
    let id = project_id;
    match change {
        Change::Remove => {
            db::query!(
                "UPDATE projects SET webhook_url = NULL, webhook_secret_enc = NULL, updated_at = now() WHERE id = {id}"
            )
            .update()
            .await?;
        }
        Change::Set { url, sealed } => {
            db::query!(
                "UPDATE projects SET webhook_url = COALESCE({url}, webhook_url), \
                   webhook_secret_enc = COALESCE({sealed}, webhook_secret_enc), updated_at = now() WHERE id = {id}"
            )
            .update()
            .await?;
        }
    }
    Ok(())
}

/// The project's webhook for its settings: its URL, whether a secret is set (never the secret), the events and its
/// last delivery. `null` with none.
///
/// # Errors
/// On a database error.
pub async fn settings(project: &Project) -> laravel::Result<serde_json::Value> {
    let Some(url) = &project.webhook_url else { return Ok(serde_json::Value::Null) };
    let last = last_delivery(project.id, "build.completed").await?;
    let mut events = EVENTS.to_vec();
    if super::feedback_events::staff_project().await?.is_some_and(|(id, _)| id == project.id) {
        events.push(super::feedback_events::EVENT);
    }
    Ok(serde_json::json!({
        "url": url,
        "secret_set": project.webhook_secret_enc.is_some(),
        "events": events,
        "last_delivery": last,
    }))
}

/// The project's newest delivery of the same kind as `event` (the part before its dot: `build` for the webhook's
/// events, `slack` for its Slack reminders), for its settings; `null` with none.
///
/// # Errors
/// On a database error.
pub async fn last_delivery(project_id: i64, event: &str) -> laravel::Result<serde_json::Value> {
    let id = project_id;
    let kind = event.split('.').next().unwrap_or_default();
    let last = db::query!(
        "SELECT event, state, attempts, response_status, last_error, created_at, sent_at FROM webhook_deliveries \
         WHERE project_id = {id} AND split_part(event, '.', 1) = {kind} ORDER BY id DESC LIMIT 1"
    )
    .select_one()
    .await?;
    Ok(match last {
        Some(r) => serde_json::json!({
            "event": r.try_get::<String>("event")?,
            "state": r.try_get::<String>("state")?,
            "attempts": r.try_get::<i32>("attempts")?,
            "response_status": r.try_get::<Option<i32>>("response_status")?,
            "error": r.try_get::<Option<String>>("last_error")?,
            "at": r.try_get::<laravel::time::Timestamp>("created_at")?,
            "sent_at": r.try_get::<Option<laravel::time::Timestamp>>("sent_at")?,
        }),
        None => serde_json::Value::Null,
    })
}

/// A build's event body: the event, the project, and the build as `list_builds` shows it, with its URL.
///
/// # Errors
/// On a database error.
pub async fn payload(event: &str, build: &Build, project: &Project) -> laravel::Result<serde_json::Value> {
    let org = crate::models::Organization::find_or_fail(project.organization_id).await?;
    let app_url = laravel::config().section::<crate::config::HostUrls>().app_url().trim_end_matches('/').to_string();
    let path = format!("{}/{}", org.slug, project.slug);
    Ok(serde_json::json!({
        "event": event,
        // When it happened, to put deliveries that arrive out of order (a retry) back in order
        "at": laravel::time::Timestamp::now(),
        "project": path,
        "build": {
            "number": build.number,
            "name": build.name,
            "branch": build.branch,
            "commit": build.commit_sha,
            "pr_number": build.pr_number,
            "queued_pr": super::merge_queue::queued_pr(&build.branch),
            "mode": build.mode,
            "state": build.state,
            "conclusion": build.conclusion,
            "review_state": build.review_state,
            "url": format!("{app_url}/{path}/builds/{}", build.number),
        },
    }))
}

/// Record a delivery, once per `dedupe_key`; returns whether it's new.
async fn queue(
    project_id: i64,
    build: &Build,
    event: &str,
    dedupe_key: &str,
    body: serde_json::Value,
) -> laravel::Result<bool> {
    let build_id = build.id;
    let inserted: Option<i64> = db::query!(
        "INSERT INTO webhook_deliveries (project_id, build_id, event, dedupe_key, payload) \
         VALUES ({project_id}, {build_id}, {event}, {dedupe_key}, {body}) ON CONFLICT (dedupe_key) DO NOTHING RETURNING id"
    )
    .scalar()
    .await?;
    Ok(inserted.is_some())
}

/// Queue a build's events for its project's webhook, if it has one: `build.completed` once it has concluded or failed,
/// and again each time its state or review state changes after that (back to an earlier one too: approved, rejected,
/// approved again), with `build.waiting` beside it whenever it's waiting for review (concluded, and again when its
/// pull request reopens). Returns how many it queued.
///
/// # Errors
/// On a database error.
pub async fn on_build_changed(build: &Build) -> laravel::Result<usize> {
    if build.state != "completed" && build.state != "failed" {
        return Ok(0);
    }
    let Some(project) = Project::find(build.project_id).await? else { return Ok(0) };
    if project.webhook_url.is_none() || project.webhook_secret_enc.is_none() {
        return Ok(0);
    }
    let id = build.id;
    // The build's last `build.completed` said this already: nothing new
    let last = db::query!(
        "SELECT payload->'build'->>'state' AS state, payload->'build'->>'review_state' AS review_state, \
           (SELECT COUNT(*) FROM webhook_deliveries WHERE build_id = {id} AND event = 'build.completed') AS sent \
         FROM webhook_deliveries WHERE build_id = {id} AND event = 'build.completed' ORDER BY id DESC LIMIT 1"
    )
    .select_one()
    .await?;
    let seq = match &last {
        Some(r) => {
            let said = (r.try_get::<Option<String>>("state")?, r.try_get::<Option<String>>("review_state")?);
            if said == (Some(build.state.clone()), Some(build.review_state.clone())) {
                return Ok(0);
            }
            r.try_get::<i64>("sent")?
        }
        None => 0,
    };
    // Keyed by how many came before, so two listeners for the same change queue it once
    let mut events = vec![("build.completed", format!("build.completed:{id}:{seq}"))];
    if build.state == "completed" && build.review_state == "pending" {
        events.push(("build.waiting", format!("build.waiting:{id}:{seq}")));
    }
    let mut queued = 0;
    for (event, key) in events {
        let body = payload(event, build, &project).await?;
        queued += usize::from(queue(project.id, build, event, &key, body).await?);
    }
    Ok(queued)
}

/// A build changed: its project's webhook hears of it (`build.waiting`, `build.completed`), and the delivery job runs.
#[laravel::event::listener]
pub async fn post_to_the_project_webhook(
    event: laravel::event::Event<crate::events::BuildChanged>,
) -> laravel::Result<()> {
    let Some(build) = Build::find(event.build_id).await? else { return Ok(()) };
    if on_build_changed(&build).await? > 0 {
        crate::jobs::project_webhooks::DeliverWebhooks.dispatch().await?;
    }
    Ok(())
}
