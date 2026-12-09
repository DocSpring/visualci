//! Agents' near misses, answered rather than refused: an argument named as another tool's output names it (`number`
//! from `list_builds` for `get_build`'s `build`), and a project the caller can't see, answered with the ones it can.
//! Counted from agents' calls on 8–9 Dec 2026 (sc-11821): 58 of 872 were refused for these and sent again.

use laravel::db;
use rmcp::model::{CallToolResponse, ContentBlock as Content};

use crate::auth::{Principal, Via};

/// `(tools, the name agents send, the tool's argument)`. An empty tool list means every tool that takes the argument
/// and has no argument of the name sent. Only names seen in agents' calls go here; anything else is refused as before.
const NAMES: &[(&[&str], &str, &str)] = &[
    (&[], "number", "build"),
    (&[], "organization", "org"),
    (&["get_snapshot", "snapshot_history", "review_page"], "snapshot", "name"),
    (&["support_send"], "message", "description"),
];

/// Rename the arguments sent under a name agents reach for to the tool's own, when the tool takes that argument, has
/// none of the name sent, and the call doesn't also give the real one. Returns a note for each ("Read `number` as
/// `build`."), for the result to carry so the agent learns the documented name.
pub(crate) fn rename(
    tool: &rmcp::model::Tool,
    arguments: Option<&mut serde_json::Map<String, serde_json::Value>>,
) -> Vec<String> {
    let Some(arguments) = arguments else { return vec![] };
    let empty = serde_json::Map::new();
    let properties = tool.input_schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    let mut notes = vec![];
    for (tools, sent, real) in NAMES {
        let applies = tools.is_empty() || tools.contains(&tool.name.as_ref());
        if !applies
            || !properties.contains_key(*real)
            || properties.contains_key(*sent)
            || arguments.contains_key(*real)
        {
            continue;
        }
        if let Some(value) = arguments.remove(*sent) {
            arguments.insert((*real).to_string(), value);
            notes.push(format!("Read `{sent}` as `{real}`: {} takes `{real}`.", tool.name));
        }
    }
    notes
}

/// Put the notes first in the result's content, as text of their own, so the answer itself is unchanged.
pub(crate) fn with_notes(
    notes: &[String],
    result: Result<CallToolResponse, rmcp::ErrorData>,
) -> Result<CallToolResponse, rmcp::ErrorData> {
    match result {
        Ok(CallToolResponse::Complete(mut r)) if !notes.is_empty() => {
            r.content.insert(0, Content::text(notes.join("\n")));
            Ok(CallToolResponse::Complete(r))
        }
        other => other,
    }
}

/// "no project acme/web that you can see", with up to five projects the caller can see, the closest first: a project
/// of the same name, then one in the same organization, then the rest by name.
pub(crate) async fn not_found(principal: &Principal, wanted: &str) -> laravel::Result<String> {
    let mut message = format!("no project {wanted} that you can see");
    let Some(user) = principal.user() else { return Ok(message) };
    let user_id = user.id;
    let staff = user.staff && matches!(principal, Principal::User { via: Via::Admin { .. }, .. });
    let rows = if staff {
        db::query!(
            "SELECT o.slug AS org, p.slug AS project FROM projects p JOIN organizations o ON o.id = p.organization_id \
             WHERE p.deleted_at IS NULL"
        )
        .select()
        .await?
    } else {
        db::query!(
            "SELECT o.slug AS org, p.slug AS project FROM projects p JOIN organizations o ON o.id = p.organization_id \
             JOIN memberships m ON m.organization_id = o.id AND m.user_id = {user_id} WHERE p.deleted_at IS NULL"
        )
        .select()
        .await?
    };
    let mut seen = Vec::with_capacity(rows.len());
    for r in rows {
        seen.push((r.try_get::<String>("org")?, r.try_get::<String>("project")?));
    }
    let closest = closest(wanted, seen);
    if !closest.is_empty() {
        message.push_str(". Projects you can see: ");
        message.push_str(&closest.join(", "));
    }
    Ok(message)
}

/// Up to five `org/project` names, ranked against the one wanted.
fn closest(wanted: &str, mut seen: Vec<(String, String)>) -> Vec<String> {
    let (org, project) = wanted.split_once('/').unwrap_or(("", wanted));
    seen.sort_by_key(|(o, p)| (p != project, o != org, format!("{o}/{p}")));
    seen.into_iter().take(5).map(|(o, p)| format!("{o}/{p}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &'static str, properties: &[&str]) -> rmcp::model::Tool {
        let props: serde_json::Map<String, serde_json::Value> =
            properties.iter().map(|p| ((*p).to_string(), serde_json::json!({ "type": "string" }))).collect();
        let schema = serde_json::json!({ "type": "object", "properties": props });
        rmcp::model::Tool::new(name, "", std::sync::Arc::new(schema.as_object().cloned().unwrap_or_default()))
    }

    fn args(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        v.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn names_from_other_tools_output_are_read_as_the_tools_own() {
        let mut a = args(serde_json::json!({ "number": 3, "project": "acme/web" }));
        let notes = rename(&tool("get_build", &["build", "project"]), Some(&mut a));
        assert_eq!(a, args(serde_json::json!({ "build": 3, "project": "acme/web" })));
        assert_eq!(notes, ["Read `number` as `build`: get_build takes `build`."]);

        let mut a = args(serde_json::json!({ "build": 3, "snapshot": "home" }));
        rename(&tool("get_snapshot", &["build", "name"]), Some(&mut a));
        assert_eq!(a, args(serde_json::json!({ "build": 3, "name": "home" })));
    }

    #[test]
    fn anything_else_is_left_for_the_refusal() {
        // The real argument given too: both stay, and `number` is refused as unknown.
        let mut a = args(serde_json::json!({ "number": 3, "build": 4 }));
        assert!(rename(&tool("get_build", &["build"]), Some(&mut a)).is_empty());
        assert!(a.contains_key("number"));
        // `snapshot` means `name` only on the tools whose `name` is a snapshot's.
        let mut a = args(serde_json::json!({ "snapshot": "home" }));
        assert!(rename(&tool("create_project", &["name", "org"]), Some(&mut a)).is_empty());
        // A tool that takes the name sent keeps it.
        let mut a = args(serde_json::json!({ "number": 3 }));
        assert!(rename(&tool("list_builds", &["number", "build"]), Some(&mut a)).is_empty());
    }

    #[test]
    fn the_closest_projects_come_first() {
        let seen = [("acme", "docs"), ("beta", "web"), ("acme", "web"), ("acme", "api"), ("zeta", "x"), ("a", "b")]
            .map(|(o, p)| (o.to_string(), p.to_string()))
            .to_vec();
        assert_eq!(closest("acme/web", seen), ["acme/web", "beta/web", "acme/api", "acme/docs", "a/b"]);
    }
}
