//! The admin server's `logs` tool: production's log lines for one request or one build, masked
//! ([`crate::domain::logs`]). Only those two keys, so it reads what a report or a build points at, never browses.

use super::*;
use crate::domain::logs::{self, Key};
use crate::models::Build;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct LogsArgs {
    /// A request's id: its `x-request-id`, as feedback reports carry them. Or give `project` and `build`.
    pub request_id: Option<String>,
    /// `org/project`, with `build`.
    pub project: Option<String>,
    /// The build's number, with `project`.
    pub build: Option<i32>,
    /// The lowest level shown: error (the default), warning, info or debug.
    pub level: Option<String>,
    /// Only lines with this text.
    pub contains: Option<String>,
    /// How far back to read, in minutes (default 60, at most 1440).
    pub minutes: Option<u32>,
    /// At most this many lines, newest first (default 50, at most 200).
    pub limit: Option<u32>,
    /// Why, for the audit log.
    pub reason: String,
}

#[tool_router(router = log_tools, vis = "pub(super)")]
impl VisualCiAdmin {
    #[tool(
        description = "Production's log lines for one request (request_id) or one build (project and build), newest first, with secrets, emails and IP addresses masked. From the last hour unless minutes says otherwise (at most a day). Needs a reason.",
        annotations(title = "Read production logs", read_only_hint = true, open_world_hint = false)
    )]
    async fn logs(&self, Parameters(a): Parameters<LogsArgs>) -> Result<CallToolResult, ErrorData> {
        if let Some(e) = no_reason(&a.reason) {
            return Ok(e);
        }
        let level = a.level.as_deref().unwrap_or("error");
        let Some(levels) = logs::levels(level) else {
            return Ok(tool_error("level is one of error, warning, info or debug"));
        };
        let key = match (a.request_id.as_deref(), a.project.as_deref(), a.build) {
            (Some(id), None, None) if logs::is_request_id(id) => Key::Request(id.to_string()),
            (Some(_), None, None) => {
                return Ok(tool_error("a request_id is 1 to 128 letters, digits, `-`, `_`, `.` or `:`"));
            }
            (None, Some(project), Some(number)) => match build_of(project, number).await.map_err(internal)? {
                Ok(id) => Key::Build(id),
                Err(why) => return Ok(tool_error(why)),
            },
            _ => return Ok(tool_error("give a request_id, or project and build: one request's or one build's lines")),
        };
        let contains = a.contains.as_deref().filter(|c| !c.trim().is_empty());
        let query = logs::query(&key, levels, contains);
        let minutes = a.minutes.unwrap_or(60).clamp(1, logs::MOST_MINUTES);
        let limit = a.limit.unwrap_or(50).clamp(1, logs::MOST_LINES);
        match logs::read(&query, minutes, limit).await.map_err(internal)? {
            Ok(found) => Ok(structured(json!({
                "query": query, "minutes": minutes, "level": level, "truncated": found.truncated,
                "lines": untrusted(json!(found.lines)),
            }))),
            Err(why) => Ok(tool_error(why)),
        }
    }
}

/// A build's id, by its project's `org/project` and its number.
async fn build_of(project: &str, number: i32) -> laravel::Result<Result<i64, String>> {
    let Some((org, slug)) = project.split_once('/') else {
        return Ok(Err("name the project as `org/project`".to_string()));
    };
    let Some(p) = crate::http::api::project_by_slugs(org, slug).await? else {
        return Ok(Err(format!("no project {project}")));
    };
    let build = Build::query().filter(Build::project_id.eq(p.id)).filter(Build::number.eq(number)).first().await?;
    Ok(build.map(|b| b.id).ok_or_else(|| format!("no build {number} in {project}")))
}
