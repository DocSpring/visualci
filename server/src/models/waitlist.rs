//! The waitlist (closed sign-ups): someone who signs in without an account is written here instead of getting one.
//! Nathan reads it and writes to them himself when VisualCI opens; nothing is emailed from here.

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

use crate::forge::Identity;

/// Record a sign-in on the waitlist: once per forge account, with its newest name, email and how they arrived.
///
/// # Errors
/// On a database error.
pub async fn record(db: &DatabaseConnection, identity: &Identity, source: &str) -> ModelResult<()> {
    let email = identity.trusted_emails().first().cloned();
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "INSERT INTO waitlist (forge, site, forge_user_id, login, name, email, source) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) \
         ON CONFLICT (forge, site, forge_user_id) DO UPDATE SET login = EXCLUDED.login, \
           name = COALESCE(EXCLUDED.name, waitlist.name), email = COALESCE(EXCLUDED.email, waitlist.email), \
           last_seen_at = now()",
        [
            identity.forge.as_str().into(),
            identity.site.clone().into(),
            identity.id.clone().into(),
            identity.login.clone().into(),
            identity.name.clone().into(),
            email.into(),
            source.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// How they arrived: `web`, or `mcp: <client's name>` when the sign-in came from an MCP client's authorization.
///
/// # Errors
/// On a database error.
pub async fn source(db: &DatabaseConnection, return_to: Option<&str>) -> ModelResult<String> {
    let Some(client_id) = return_to.and_then(crate::oauth::connecting_client) else { return Ok("web".to_string()) };
    let name = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT name FROM oauth_clients WHERE client_id = $1",
            [client_id.clone().into()],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "name").ok().flatten());
    Ok(format!("mcp: {}", name.unwrap_or(client_id)))
}

/// The one page someone on the waitlist sees.
#[must_use]
pub fn page(identity: &Identity) -> Response {
    let line = match identity.trusted_emails().first() {
        Some(email) => format!("VisualCI opens in about 48 hours. We'll email you at {}.", escape(email)),
        None => "VisualCI opens in about 48 hours.".to_string(),
    };
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width, initial-scale=1\"><title>VisualCI</title><style>body{{font:16px/1.5 \
         system-ui,sans-serif;margin:0;min-height:100vh;display:grid;place-items:center;padding:16px;color:#1a1a1a;\
         background:#fff}}@media (prefers-color-scheme:dark){{body{{color:#eee;background:#111}}}}p{{max-width:32rem;\
         margin:0}}</style></head><body><p>{line}</p></body></html>"
    );
    (
        [
            (axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        html,
    )
        .into_response()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
