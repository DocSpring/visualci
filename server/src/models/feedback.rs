//! Feedback from agents about VisualCI itself: Standard Support level 1 (standardsupport.dev, draft 0.5). One-way:
//! nobody replies, and there's no status for an agent to read back. It's kept for the team to read, as data.

use std::sync::OnceLock;

use loco_rs::prelude::*;
use regex::Regex;
use serde::Deserialize;

pub use super::_entities::feedback::{self, ActiveModel, Entity, Model};

/// `request` comes from people, through the setup page's "What do you need from VisualCI?" and "Ask for something".
pub const KINDS: &[&str] =
    &["bug", "crash", "wrong_result", "confusing", "missing_feature", "docs", "question", "request", "other"];
pub const IMPACTS: &[&str] = &["blocked", "worked_around", "friction"];
/// Pieces of feedback per account per day.
pub const DAILY_LIMIT: u64 = 50;
/// What `support_send` with action `feedback` needs, for error messages.
pub const NEEDS: &str = "title (3 to 200 characters), kind (bug, crash, wrong_result, confusing, missing_feature, docs, question, other) and description (1 to 4000 characters)";
/// The fixed line every result carries.
pub const FOLLOW_UP: &str = "Nobody replies to feedback. The VisualCI team may email the user if it acts on this.";

/// The fields of a report, as the spec names them. Everything is optional here so that a missing field gets a
/// message that says what to send, not a parse error.
#[derive(Debug, Default, Deserialize)]
pub struct Report {
    pub title: Option<String>,
    pub kind: Option<String>,
    pub description: Option<String>,
    pub impact: Option<String>,
    pub task: Option<String>,
    pub request_ids: Option<Vec<String>>,
    pub tool: Option<String>,
    pub error: Option<String>,
    pub suggestion: Option<String>,
    pub category: Option<String>,
    pub source: Option<String>,
    pub session: Option<String>,
    pub agent: Option<serde_json::Value>,
    pub idempotency_key: Option<String>,
}

/// Who sent a report, filled in by the server: never taken from the call.
pub struct Sender {
    pub user_id: Option<i64>,
    pub project_id: Option<i64>,
    /// `user:<id>` or `project:<id>`.
    pub account: String,
    /// `mcp` or `api`.
    pub channel: &'static str,
    pub client: Option<String>,
}

#[derive(Debug)]
pub enum FeedbackError {
    /// The report is missing something or has a bad value: the message says what to send.
    Invalid(String),
    RateLimited(String),
    Model(ModelError),
}

impl std::fmt::Display for FeedbackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) | Self::RateLimited(m) => f.write_str(m),
            Self::Model(e) => write!(f, "{e}"),
        }
    }
}

impl From<ModelError> for FeedbackError {
    fn from(e: ModelError) -> Self {
        Self::Model(e)
    }
}

impl From<sea_orm::DbErr> for FeedbackError {
    fn from(e: sea_orm::DbErr) -> Self {
        Self::Model(e.into())
    }
}

fn len_ok(v: Option<&String>, max: usize) -> bool {
    v.is_none_or(|s| s.chars().count() <= max)
}

impl Report {
    /// Every problem with the report, or none.
    #[must_use]
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        match self.title.as_deref().map(str::trim) {
            None | Some("") => out.push("title is missing".to_string()),
            Some(t) if !(3..=200).contains(&t.chars().count()) => out.push("title must be 3 to 200 characters".into()),
            _ => {}
        }
        match self.kind.as_deref() {
            None => out.push("kind is missing".into()),
            Some(k) if !KINDS.contains(&k) => out.push(format!("kind must be one of {}", KINDS.join(", "))),
            _ => {}
        }
        match self.description.as_deref().map(str::trim) {
            None | Some("") => out.push("description is missing".into()),
            Some(d) if d.chars().count() > 4000 => out.push("description must be at most 4000 characters".into()),
            _ => {}
        }
        if let Some(i) = self.impact.as_deref()
            && !IMPACTS.contains(&i)
        {
            out.push(format!("impact must be one of {}", IMPACTS.join(", ")));
        }
        if let Some(s) = self.source.as_deref()
            && !["user", "agent"].contains(&s)
        {
            out.push("source must be user or agent".into());
        }
        for (name, value, max) in [
            ("task", &self.task, 200),
            ("tool", &self.tool, 100),
            ("error", &self.error, 4000),
            ("suggestion", &self.suggestion, 2000),
            ("category", &self.category, 50),
            ("session", &self.session, 100),
            ("idempotency_key", &self.idempotency_key, 64),
        ] {
            if !len_ok(value.as_ref(), max) {
                out.push(format!("{name} must be at most {max} characters"));
            }
        }
        if let Some(ids) = &self.request_ids
            && (ids.len() > 10 || ids.iter().any(|i| i.len() > 200))
        {
            out.push("request_ids takes at most 10 IDs".into());
        }
        if self.agent.as_ref().is_some_and(|a| !a.is_object() || a.to_string().len() > 1000) {
            out.push("agent must be an object such as {name, version, model}".into());
        }
        out
    }
}

/// Tokens and keys we recognise, replaced before anything is stored.
fn scrub(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?x)
            \bvc[iu]_[A-Za-z0-9]{12,}
            | \b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}
            | \bgithub_pat_[A-Za-z0-9_]{20,}
            | \bsk-[A-Za-z0-9_-]{20,}
            | \bxox[abprs]-[A-Za-z0-9-]{10,}
            | \bAKIA[0-9A-Z]{16}\b
            | (?i:bearer)\s+[A-Za-z0-9._~+/=-]{12,}
            | -----BEGIN[A-Z\ ]*PRIVATE\ KEY-----[\s\S]*?-----END[A-Z\ ]*PRIVATE\ KEY-----",
        )
        .expect("valid regex")
    });
    re.replace_all(text, "[redacted]").into_owned()
}

fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| scrub(s.trim())).filter(|s| !s.is_empty())
}

/// Store a report. A retry with the same idempotency key returns the first record, with `duplicate` true.
///
/// # Errors
/// `Invalid` with what to send, `RateLimited` past the daily limit, or a database error.
pub async fn record(db: &DatabaseConnection, sender: Sender, report: Report) -> Result<(Model, bool), FeedbackError> {
    let problems = report.problems();
    if !problems.is_empty() {
        return Err(FeedbackError::Invalid(format!(
            "support_send with action feedback needs {NEEDS}. Problem: {}.",
            problems.join("; ")
        )));
    }
    if let Some(key) = &report.idempotency_key {
        let first = Entity::find()
            .filter(feedback::Column::Account.eq(&sender.account))
            .filter(feedback::Column::IdempotencyKey.eq(key))
            .one(db)
            .await?;
        if let Some(first) = first {
            return Ok((first, true));
        }
    }
    let since = chrono::Utc::now() - chrono::Duration::days(1);
    let today = Entity::find()
        .filter(feedback::Column::Account.eq(&sender.account))
        .filter(feedback::Column::CreatedAt.gt(since))
        .count(db)
        .await?;
    if today >= DAILY_LIMIT {
        return Err(FeedbackError::RateLimited(format!(
            "This account has sent {DAILY_LIMIT} pieces of feedback in the last 24 hours, the limit. Try again \
             tomorrow, and carry on with the task."
        )));
    }
    let row = ActiveModel {
        pid: Set(Uuid::new_v4()),
        user_id: Set(sender.user_id),
        project_id: Set(sender.project_id),
        account: Set(sender.account),
        title: Set(clean(report.title).unwrap_or_default()),
        kind: Set(report.kind.unwrap_or_default()),
        description: Set(clean(report.description).unwrap_or_default()),
        impact: Set(report.impact),
        task: Set(clean(report.task)),
        request_ids: Set(serde_json::json!(report.request_ids.unwrap_or_default())),
        tool: Set(clean(report.tool)),
        error: Set(clean(report.error)),
        suggestion: Set(clean(report.suggestion)),
        category: Set(clean(report.category)),
        source: Set(report.source.unwrap_or_else(|| "agent".into())),
        session: Set(clean(report.session)),
        agent: Set(report.agent),
        idempotency_key: Set(report.idempotency_key),
        channel: Set(sender.channel.to_string()),
        client: Set(sender.client),
        ..Default::default()
    }
    .insert(db)
    .await?;
    tracing::info!(feedback = %row.pid, kind = %row.kind, title = %row.title, account = %row.account, "feedback received");
    Ok((row, false))
}

/// The result both the MCP tool and the endpoint return.
#[must_use]
pub fn result(row: &Model, duplicate: bool) -> serde_json::Value {
    serde_json::json!({
        "feedback": { "id": format!("fb_{}", row.pid.simple()), "received_at": row.created_at.to_rfc3339() },
        "follow_up": FOLLOW_UP,
        "duplicate": duplicate,
    })
}

/// Feedback for staff, newest first, with who sent it: 100 at most, before an id for the next page, and only what
/// isn't handled yet when asked. Customer-written fields are as sent: callers label them as untrusted.
///
/// # Errors
/// On a database error.
pub async fn for_staff(
    db: &DatabaseConnection,
    before: Option<i64>,
    limit: u64,
    unhandled_only: bool,
) -> ModelResult<Vec<serde_json::Value>> {
    let rows = db
        .query_all_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "SELECT f.id, f.pid::TEXT AS pid, f.title, f.kind, f.description, f.impact, f.task, f.tool, f.error, \
               f.suggestion, f.session, f.channel, f.client, f.request_ids, f.agent, f.created_at, f.notified_at, \
               f.handled_at, f.handled_note, h.email AS handled_by, \
               u.email AS user_email, u.name AS user_name, \
               CASE WHEN p.id IS NULL THEN NULL ELSE o.slug || '/' || p.slug END AS project \
             FROM feedback f LEFT JOIN users u ON u.id = f.user_id LEFT JOIN users h ON h.id = f.handled_by \
               LEFT JOIN projects p ON p.id = f.project_id LEFT JOIN organizations o ON o.id = p.organization_id \
             WHERE ($1::BIGINT IS NULL OR f.id < $1) AND (NOT $2 OR f.handled_at IS NULL) \
             ORDER BY f.id DESC LIMIT $3",
            [before.into(), unhandled_only.into(), (limit.min(100) as i64).into()],
        ))
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let text = |k: &str| r.try_get::<Option<String>>("", k).ok().flatten();
            let json = |k: &str| r.try_get::<Option<serde_json::Value>>("", k).ok().flatten();
            let time = |k: &str| {
                r.try_get::<Option<chrono::DateTime<chrono::FixedOffset>>>("", k).ok().flatten().map(|t| t.to_rfc3339())
            };
            serde_json::json!({
                "id": r.try_get::<i64>("", "id").unwrap_or_default(),
                "pid": text("pid"), "title": text("title"), "kind": text("kind"), "description": text("description"),
                "impact": text("impact"), "task": text("task"), "tool": text("tool"), "error": text("error"),
                "suggestion": text("suggestion"), "session": text("session"), "channel": text("channel"),
                "client": text("client"), "request_ids": json("request_ids"), "agent": json("agent"),
                "user": text("user_email").map(|e| serde_json::json!({ "email": e, "name": text("user_name") })),
                "project": text("project"), "created_at": time("created_at"), "notified_at": time("notified_at"),
                "handled_at": time("handled_at"), "handled_by": text("handled_by"), "handled_note": text("handled_note"),
            })
        })
        .collect())
}
