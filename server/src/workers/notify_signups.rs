//! Tells the team about each new sign-up, once: an email to `settings.email.team` (support@visualci.com, which lands in
//! DocSpring's Intercom) with who it is, their organization, how they signed up, how they heard about VisualCI and
//! anything they asked for. Its Reply-To is the person, so a reply from Intercom reaches them.
//!
//! The answers come just after signing up, so it goes out when "How did you hear" is answered or skipped, or ten
//! minutes after sign-up, whichever is first. `feedback:notify` sends any that a restart lost, and `/status` reports
//! the oldest one not sent, so a stuck notifier alerts.

use std::time::Duration;

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

use crate::{
    email,
    models::{
        _entities::{feedback, users},
        heard_about, organizations,
    },
    settings::Settings,
};

/// How long after sign-up the email waits for the answers.
pub const WAIT_MINUTES: i64 = 10;

/// Send what's ready now, in the background.
pub fn notify_now(ctx: &AppContext) {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        if let Err(e) = notify_pending(&ctx).await {
            tracing::warn!(error = %e, "sign-up notifications");
        }
    });
}

/// Send it once the wait is over (or sooner, when the person answers).
pub fn notify_soon(ctx: &AppContext) {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(u64::try_from(WAIT_MINUTES * 60).unwrap_or(600) + 5)).await;
        if let Err(e) = notify_pending(&ctx).await {
            tracing::warn!(error = %e, "sign-up notifications");
        }
    });
}

/// The email's text.
pub fn body(user: &users::Model, login: Option<&str>, orgs: &[String], requests: &[String], app_url: &str) -> String {
    let who = match login {
        Some(login) => format!("{} (@{login}) <{}>", user.name, user.email),
        None => format!("{} <{}>", user.name, user.email),
    };
    let heard = match heard_about::summary(user.heard_about_source.as_deref(), user.heard_about_detail.as_deref()) {
        Some(s) => s,
        None if user.heard_about_pending => "not answered yet".to_string(),
        None => "skipped".to_string(),
    };
    let mut lines = vec![
        format!("New sign-up: {who}"),
        format!("Signed up with: {}", user.signup_via.as_deref().unwrap_or("unknown")),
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

/// Email the team about every sign-up that's ready (answered, or past the wait) and not yet sent, up to 20. Each is
/// claimed before sending, so two runs never send one twice; a failed send releases it for the next run. Returns how
/// many it sent.
///
/// # Errors
/// On a database error, or when Postmark refuses a message.
pub async fn notify_pending(ctx: &AppContext) -> Result<usize> {
    let settings = Settings::from_context(ctx)?;
    let Some(email_settings) = settings.email.as_ref() else { return Ok(0) };
    let db = &ctx.db;
    let ready = users::Entity::find()
        .from_raw_sql(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT * FROM users WHERE signup_notified_at IS NULL \
               AND (NOT heard_about_pending OR created_at < now() - make_interval(mins => $1)) \
             ORDER BY id LIMIT 20",
            [i32::try_from(WAIT_MINUTES).unwrap_or(10).into()],
        ))
        .all(db)
        .await?;
    let app_url = settings.app_url();
    let mut sent = 0;
    for user in ready {
        let claimed = db
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE users SET signup_notified_at = now() WHERE id = $1 AND signup_notified_at IS NULL",
                [user.id.into()],
            ))
            .await?
            .rows_affected();
        if claimed == 0 {
            continue;
        }
        let orgs: Vec<String> =
            organizations::Model::for_user(db, user.id).await?.into_iter().map(|o| o.slug).collect();
        let requests: Vec<String> = feedback::Entity::find()
            .filter(feedback::Column::UserId.eq(user.id))
            .filter(feedback::Column::Kind.eq("request"))
            .order_by_asc(feedback::Column::Id)
            .all(db)
            .await?
            .into_iter()
            .map(|f| f.description)
            .collect();
        let login = crate::models::identities::login_of(db, user.id).await?;
        let text = body(&user, login.as_deref(), &orgs, &requests, app_url);
        let subject = format!("New VisualCI sign-up: {}", login.as_deref().unwrap_or(&user.name));
        let message =
            email::Message { to: &email_settings.team, subject: &subject, text: &text, reply_to: Some(&user.email) };
        if let Err(e) = email::send(email_settings, &message).await {
            db.execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE users SET signup_notified_at = NULL WHERE id = $1",
                [user.id.into()],
            ))
            .await?;
            return Err(e);
        }
        sent += 1;
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_email_says_who_how_and_what_they_asked_for() {
        let user: super::users::Model = serde_json::from_value(serde_json::json!({
            "id": 1, "pid": "00000000-0000-0000-0000-000000000001", "email": "ada@example.com", "password": "",
            "api_key": "k", "name": "Ada", "staff": false,
            "heard_about_source": "ai_assistant", "heard_about_detail": "Claude", "heard_about_pending": false,
            "signup_via": "github, from an MCP client's sign-in", "email_low_credits": true, "email_receipts": true,
            "created_at": "2026-12-01T00:00:00+00:00", "updated_at": "2026-12-01T00:00:00+00:00",
        }))
        .unwrap();
        let text = super::body(
            &user,
            Some("ada"),
            &["ada".into()],
            &["Buildkite with Cypress".into()],
            "https://app.visualci.com",
        );
        assert!(text.contains("New sign-up: Ada (@ada) <ada@example.com>"), "{text}");
        assert!(text.contains("Signed up with: github, from an MCP client's sign-in"));
        assert!(text.contains("Heard about VisualCI from: AI assistant: Claude"));
        assert!(text.contains("Organization: https://app.visualci.com/ada"));
        assert!(text.contains("Buildkite with Cypress"));
    }
}
