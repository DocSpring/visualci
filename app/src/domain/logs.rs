//! Production log lines for the admin `logs` tool (`mcp::admin_logs`): one request's or one build's, from the
//! cluster's Loki, masked ([`super::log_redaction`]).
//!
//! The query is written here, never by the caller, and always selects `namespace="visualci"`. That's the second line:
//! the first is outside the app. VisualCI's pods write to a Loki tenant of their own, and the proxy `VISUALCI_LOKI_URL`
//! names sets that tenant on every query, whatever the app sends, and answers only GET queries. Lines are read in VisualCI's JSON log format
//! (`LOG_FORMAT=json`): a request's id is in `request.id`, and a build's in its processing job's context
//! (`context.build_id`) or a line's own `build` field.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use laravel::db;
use laravel::http::client;
use serde_json::{Value, json};

use super::log_redaction;

/// Where production's logs are read from.
#[derive(Clone, envschema::Settings)]
#[settings(title = "Logs")]
pub struct Settings {
    /// The Loki query API the admin `logs` tool reads (its base URL, before `/loki/api/v1`): a proxy that answers
    /// only from VisualCI's tenant. Unset, the tool answers that logs aren't connected.
    #[env("VISUALCI_LOKI_URL")]
    pub url: Option<String>,
}

/// The longest window a call reads, and the most lines it returns.
pub const MOST_MINUTES: u32 = 24 * 60;
pub const MOST_LINES: u32 = 200;
/// The most bytes of lines one answer holds, and of one line.
const MOST_BYTES: usize = 64 * 1024;
const LINE_BYTES: usize = 4 * 1024;

/// Whose lines.
pub enum Key {
    /// A request's id (its `x-request-id`).
    Request(String),
    /// A build's id (the database's, not its number).
    Build(i64),
}

/// The levels a call asks for: this one and those above.
#[must_use]
pub fn levels(level: &str) -> Option<&'static str> {
    match level {
        "error" => Some("error"),
        "warning" => Some("error|warning"),
        "info" => Some("error|warning|info"),
        "debug" => Some("error|warning|info|debug|trace"),
        _ => None,
    }
}

/// A request id as the framework takes one: 1 to 128 letters, digits, `-`, `_`, `.` or `:`.
#[must_use]
pub fn is_request_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
}

/// `s` as a LogQL string, quoted.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The LogQL for a key's lines at these levels (`levels`), holding `contains` when given.
#[must_use]
pub fn query(key: &Key, levels: &str, contains: Option<&str>) -> String {
    let (needle, label) = match key {
        Key::Request(id) => (id.clone(), format!("request_id={}", quoted(id))),
        Key::Build(id) => {
            let id = id.to_string();
            let q = quoted(&id);
            (id, format!("(context_build_id={q} or fields_build={q} or fields_build_id={q})"))
        }
    };
    let mut q = format!(r#"{{namespace="visualci"}} |= {}"#, quoted(&needle));
    if let Some(text) = contains {
        q.push_str(&format!(" |= {}", quoted(text)));
    }
    q.push_str(&format!(" | json | {label} | level=~{}", quoted(levels)));
    q
}

/// What a read found: its lines, newest first, and whether more may have been left out (narrow the window).
pub struct Found {
    pub lines: Vec<Value>,
    pub truncated: bool,
}

/// Reads a query's lines from the last `minutes` (at most `limit`), masked. `Ok(Err)` says why it couldn't: logs
/// aren't connected, or Loki refused.
///
/// # Errors
/// On a database error, looking up the emails in the lines.
pub async fn read(query: &str, minutes: u32, limit: u32) -> laravel::Result<Result<Found, String>> {
    let settings = laravel::config().section::<Settings>().clone();
    let Some(url) = settings.url.as_deref().map(|u| u.trim_end_matches('/').to_string()) else {
        return Ok(Err("logs aren't connected on this server (VISUALCI_LOKI_URL isn't set)".to_string()));
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let start = now.saturating_sub(Duration::from_secs(u64::from(minutes.min(MOST_MINUTES)) * 60));
    let params = json!({
        "query": query, "start": start.as_nanos().to_string(), "end": now.as_nanos().to_string(),
        "limit": limit.min(MOST_LINES), "direction": "backward",
    });
    let request = client::get(format!("{url}/loki/api/v1/query_range")).query(params).timeout(Duration::from_secs(20));
    let response = match request.await {
        Ok(r) => r,
        Err(e) => return Ok(Err(format!("Loki didn't answer: {e}"))),
    };
    if !response.successful() {
        return Ok(Err(format!(
            "Loki answered HTTP {}: {}",
            response.status(),
            response.text().chars().take(300).collect::<String>()
        )));
    }
    let body: Value = match response.json() {
        Ok(b) => b,
        Err(e) => return Ok(Err(format!("Loki's answer wasn't JSON: {e}"))),
    };
    Ok(Ok(found(&body, limit.min(MOST_LINES)).await?))
}

/// The lines in a `query_range` answer (streams of `[nanoseconds, line]`), newest first, masked and cut to size.
/// `truncated` when the answer was cut to 64 KB, or Loki sent all `limit` lines it was asked for (there may be more).
async fn found(body: &Value, limit: u32) -> laravel::Result<Found> {
    let mut lines: Vec<(u128, String, String)> = Vec::new();
    for stream in body["data"]["result"].as_array().into_iter().flatten() {
        let pod = stream["stream"]["pod"].as_str().unwrap_or_default().to_string();
        for v in stream["values"].as_array().into_iter().flatten() {
            let (Some(ns), Some(line)) = (v[0].as_str().and_then(|n| n.parse().ok()), v[1].as_str()) else { continue };
            lines.push((ns, pod.clone(), line.to_string()));
        }
    }
    lines.sort_by_key(|l| std::cmp::Reverse(l.0));
    let full = lines.len() >= limit as usize;
    let mut users = HashMap::new();
    for email in log_redaction::emails(lines.iter().map(|(_, _, l)| l.as_str())) {
        let id: Option<i64> = db::query!("SELECT id FROM users WHERE lower(email) = {email} LIMIT 1").scalar().await?;
        if let Some(id) = id {
            users.insert(email, id);
        }
    }
    let (mut out, mut bytes, mut truncated) = (Vec::new(), 0, false);
    for (ns, pod, line) in lines {
        let mut line = log_redaction::redact(&line, &users);
        if line.len() > LINE_BYTES {
            let cut = (0..=LINE_BYTES).rev().find(|i| line.is_char_boundary(*i)).unwrap_or(0);
            line.truncate(cut);
            line.push_str(" [cut]");
        }
        if bytes + line.len() > MOST_BYTES {
            truncated = true;
            break;
        }
        bytes += line.len();
        out.push(json!({ "time": time_of(ns), "pod": pod, "line": line }));
    }
    Ok(Found { lines: out, truncated: truncated || full })
}

/// Nanoseconds since 1970 as RFC 3339 in UTC, to the millisecond.
fn time_of(ns: u128) -> String {
    let ms = i64::try_from(ns / 1_000_000).unwrap_or_default();
    laravel::time::Timestamp::from_millisecond(ms).map_or_else(|_| ns.to_string(), |t| format!("{t:.3}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_always_selects_visualcis_namespace_and_quotes_what_it_is_given() {
        let q = query(&Key::Request("abc-123".into()), "error", Some(r#"a "quote" \ and } {namespace="talira"}"#));
        assert!(q.starts_with(r#"{namespace="visualci"} |= "abc-123""#), "{q}");
        assert!(q.contains(r#"|= "a \"quote\" \\ and } {namespace=\"talira\"}""#), "{q}");
        assert!(q.ends_with(r#"| json | request_id="abc-123" | level=~"error""#), "{q}");
        let b = query(&Key::Build(42), levels("warning").unwrap(), None);
        assert_eq!(
            b,
            r#"{namespace="visualci"} |= "42" | json | (context_build_id="42" or fields_build="42" or fields_build_id="42") | level=~"error|warning""#
        );
    }

    #[test]
    fn request_ids_and_levels_are_only_the_known_shapes() {
        assert!(is_request_id("460d02d5-955c-4eaf-ab27-88cce3348715"));
        assert!(!is_request_id("x\"} or {namespace=\"talira\""));
        assert!(!is_request_id(""));
        assert_eq!(levels("warning"), Some("error|warning"));
        assert_eq!(levels("everything"), None);
    }
}
