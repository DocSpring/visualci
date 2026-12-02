//! Feedback from agents about VisualCI itself: Standard Support level 1 (standardsupport.dev, draft 0.5). One-way:
//! nobody replies, and there's no status for an agent to read back. The team reads it, as data.

use std::sync::OnceLock;

use laravel::db;
use laravel::model::create;
use regex::Regex;
use serde::Deserialize;

use crate::models::Feedback;

/// `request` comes from people, through the setup page's "What do you need from VisualCI?" and "Ask for something".
pub const KINDS: &[&str] =
    &["bug", "crash", "wrong_result", "confusing", "missing_feature", "docs", "question", "request", "other"];
pub const IMPACTS: &[&str] = &["blocked", "worked_around", "friction"];
/// Pieces of feedback per account per day.
pub const DAILY_LIMIT: i64 = 50;
/// What `support_send` with action `feedback` needs, for error messages.
pub const NEEDS: &str = "title (3 to 200 characters), kind (bug, crash, wrong_result, confusing, missing_feature, docs, question, other) and description (1 to 4000 characters)";
/// The fixed line every result carries.
pub const FOLLOW_UP: &str = "Nobody replies to feedback. The VisualCI team may email the user if it acts on this.";

/// The fields of a report, as the spec names them. Everything is optional here so that a missing field gets a
/// message that says what to send, not a parse error.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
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
    Server(laravel::Error),
}

impl std::fmt::Display for FeedbackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) | Self::RateLimited(m) => f.write_str(m),
            Self::Server(e) => write!(f, "{e}"),
        }
    }
}

impl From<laravel::Error> for FeedbackError {
    fn from(e: laravel::Error) -> Self {
        Self::Server(e)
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
pub async fn record(sender: Sender, report: Report) -> Result<(Feedback, bool), FeedbackError> {
    let problems = report.problems();
    if !problems.is_empty() {
        return Err(FeedbackError::Invalid(format!(
            "support_send with action feedback needs {NEEDS}. Problem: {}.",
            problems.join("; ")
        )));
    }
    let account = sender.account.as_str();
    if let Some(key) = &report.idempotency_key
        && let Some(first) =
            Feedback::query().filter(Feedback::account.eq(account) & Feedback::idempotency_key.eq(key)).first().await?
    {
        return Ok((first, true));
    }
    let today: i64 =
        db::query!("SELECT COUNT(*) FROM feedback WHERE account = {account} AND created_at > now() - interval '1 day'")
            .scalar()
            .await?
            .unwrap_or(0);
    if today >= DAILY_LIMIT {
        return Err(FeedbackError::RateLimited(format!(
            "This account has sent {DAILY_LIMIT} pieces of feedback in the last 24 hours, the limit. Try again \
             tomorrow, and carry on with the task."
        )));
    }
    let report_key = report.idempotency_key.clone();
    let created = create!(Feedback {
        pid: laravel::str::uuid7(),
        user_id: sender.user_id,
        project_id: sender.project_id,
        account: sender.account.clone(),
        title: clean(report.title).unwrap_or_default(),
        kind: report.kind.unwrap_or_default(),
        description: clean(report.description).unwrap_or_default(),
        impact: report.impact,
        task: clean(report.task),
        request_ids: serde_json::json!(report.request_ids.unwrap_or_default()),
        tool: clean(report.tool),
        error: clean(report.error),
        suggestion: clean(report.suggestion),
        category: clean(report.category),
        source: report.source.unwrap_or_else(|| "agent".into()),
        session: clean(report.session),
        agent: report.agent,
        idempotency_key: report.idempotency_key.clone(),
        channel: sender.channel,
        client: sender.client,
    })
    .await;
    let row = match created {
        Ok(row) => row,
        // The same idempotency key sent twice at once: the other request stored it.
        Err(e) if db::is_unique_violation(&e) => {
            let key = report_key.unwrap_or_default();
            let first = Feedback::query()
                .filter(Feedback::account.eq(account) & Feedback::idempotency_key.eq(&key))
                .first()
                .await?
                .ok_or(e)?;
            return Ok((first, true));
        }
        Err(e) => return Err(e.into()),
    };
    tracing::info!(feedback = %row.pid, kind = %row.kind, title = %row.title, account = %row.account, "feedback received");
    crate::events::FeedbackReceived { feedback_id: row.id }.dispatch().await?;
    Ok((row, false))
}

/// The result both the MCP tool and the endpoint return.
#[must_use]
pub fn result(row: &Feedback, duplicate: bool) -> serde_json::Value {
    serde_json::json!({
        "feedback": { "id": format!("fb_{}", row.pid.simple()), "received_at": row.created_at.to_string() },
        "follow_up": FOLLOW_UP,
        "duplicate": duplicate,
    })
}
