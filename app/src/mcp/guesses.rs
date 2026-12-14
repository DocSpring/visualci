//! Agents' near misses, answered rather than refused: an argument named as another tool's output names it (`number`
//! from `list_builds` for `get_build`'s `build`), and a project the caller can't see, answered with the ones it can.
//! Counted from agents' calls on 8–9 Dec 2026 (sc-11821): 58 of 872 were refused for these and sent again. A project
//! named as its forge names the repository is found through the repository it's linked to, and a build's name is
//! answered with its project (sc-12744: 26 refusals on 2–12 Dec). A project named under the wrong organization
//! (`visualcihq/visualci` for `docspring/visualci`: 12 refusals on 9–12 Dec) is found when it's the one project of that
//! name the caller can see; with several, the refusal names them all and none is chosen, since a review approved in
//! the wrong project is worse than a refusal. Each project found this way is named in a note on the answer.

use laravel::db;
use rmcp::model::{CallToolResponse, ContentBlock as Content};

use crate::auth::{Principal, Via};

/// The notes [`resolve`] adds while a tool call runs, for the answer to carry ([`noting`]).
pub(crate) type Notes = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

tokio::task_local! {
    static NOTES: Notes;
}

/// Run a tool call with `notes` collecting what [`resolve`] read a project name as.
pub(crate) async fn noting<F: std::future::Future>(notes: Notes, call: F) -> F::Output {
    NOTES.scope(notes, call).await
}

fn note(text: String) {
    let _ = NOTES.try_with(|notes| {
        if let Ok(mut n) = notes.lock() {
            n.push(text);
        }
    });
}

/// `(tools, the name agents send, the tool's argument)`. An empty tool list means every tool that takes the argument
/// and has no argument of the name sent. Only names seen in agents' calls go here; anything else is refused as before.
const NAMES: &[(&[&str], &str, &str)] = &[
    (&[], "number", "build"),
    (&[], "organization", "org"),
    (&["get_snapshot", "snapshot_history", "review_page"], "snapshot", "name"),
    (&["support_send"], "message", "description"),
    (&[], "state", "states"),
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

/// A project the caller can see: its id, `org/project` and the repository it's linked to.
struct Seen {
    id: i64,
    org: String,
    project: String,
    repository: Option<String>,
}

/// The projects the caller can see: its organizations' (every one, for staff through the admin connection).
async fn visible(principal: &Principal) -> laravel::Result<(Vec<Seen>, i64, bool)> {
    let Some(user) = principal.user() else { return Ok((vec![], 0, false)) };
    let user_id = user.id;
    let staff = user.staff && matches!(principal, Principal::User { via: Via::Admin { .. }, .. });
    let rows = db::query!(
        "SELECT p.id, o.slug AS org, p.slug AS project, p.repository_url FROM projects p \
         JOIN organizations o ON o.id = p.organization_id WHERE p.deleted_at IS NULL AND ({staff} OR EXISTS \
         (SELECT 1 FROM memberships m WHERE m.organization_id = o.id AND m.user_id = {user_id})) \
         ORDER BY o.slug, p.slug"
    )
    .select()
    .await?;
    let mut seen = Vec::with_capacity(rows.len());
    for r in rows {
        seen.push(Seen {
            id: r.try_get("id")?,
            org: r.try_get("org")?,
            project: r.try_get("project")?,
            repository: r.try_get("repository_url")?,
        });
    }
    Ok((seen, user_id, staff))
}

/// Whether `url`, a project's linked repository, is `wanted` as its forge names it: exactly the URL's path after the
/// host (`owner/repo`, or a GitLab group's `group/sub/repo`), whatever the case and with or without `.git`. Never a
/// part of it: the project found is the one write tools act on.
fn is_repository(url: &str, wanted: &str) -> bool {
    let clean = |s: &str| s.trim_matches('/').trim_end_matches(".git").trim_end_matches('/').to_ascii_lowercase();
    let wanted = clean(wanted);
    let path = url.split_once("://").map_or(url, |(_, rest)| rest).split_once('/').map_or("", |(_, path)| path);
    wanted.contains('/') && clean(path) == wanted
}

/// A project named `wanted` (`org/project`) that the caller can't see by that name: the one project it can see
/// that's linked to the repository so named (`DocSpring/visualci`), or else the one project it can see with that
/// project name (`visualcihq/visualci` for `docspring/visualci`), or why not. `taken` says a project of exactly that
/// name exists that the caller can't see: then nothing else is read in its place. The refusal says what was likely
/// meant: the projects linked to that repository, when there are several; the projects with builds of that name
/// (`journeys` is a build's name, not a project's); the projects of that name; or up to five it can see.
pub(crate) async fn resolve(principal: &Principal, wanted: &str, taken: bool) -> laravel::Result<Result<i64, String>> {
    let (seen, user_id, staff) = visible(principal).await?;
    let linked: Vec<&Seen> =
        seen.iter().filter(|s| s.repository.as_deref().is_some_and(|url| is_repository(url, wanted))).collect();
    if let ([one], false) = (linked.as_slice(), taken) {
        note(format!("Read `{wanted}` as `{}/{}`, the project linked to that repository.", one.org, one.project));
        return Ok(Ok(one.id));
    }
    let mut message = format!("no project {wanted} that you can see");
    let named = |list: &[&Seen]| list.iter().map(|s| format!("{}/{}", s.org, s.project)).collect::<Vec<_>>().join(", ");
    if linked.len() > 1 {
        message.push_str(&format!(". The repository {wanted} is linked to {}: name one of them", named(&linked)));
        return Ok(Err(message));
    }
    let (_, name) = wanted.split_once('/').unwrap_or(("", wanted));
    let with_builds: Vec<String> = if name.is_empty() {
        vec![]
    } else {
        db::query!(
            "SELECT o.slug AS org, p.slug AS project FROM projects p JOIN organizations o ON o.id = p.organization_id \
         WHERE p.deleted_at IS NULL AND ({staff} OR EXISTS (SELECT 1 FROM memberships m \
         WHERE m.organization_id = o.id AND m.user_id = {user_id})) \
         AND EXISTS (SELECT 1 FROM builds b WHERE b.project_id = p.id AND b.name = {name}) ORDER BY 1, 2 LIMIT 3"
        )
        .select()
        .await?
        .iter()
        .map(|r| Ok(format!("{}/{}", r.try_get::<String>("org")?, r.try_get::<String>("project")?)))
        .collect::<laravel::Result<_>>()?
    };
    if !with_builds.is_empty() {
        message.push_str(&format!(". {name} is a build name in {}: use that project", with_builds.join(", ")));
        return Ok(Err(message));
    }
    let same: Vec<&Seen> = seen.iter().filter(|s| s.project.eq_ignore_ascii_case(name)).collect();
    if let ([one], false) = (same.as_slice(), taken) {
        note(format!("Read `{wanted}` as `{}/{}`, the one project named {name} you can see.", one.org, one.project));
        return Ok(Ok(one.id));
    }
    if !same.is_empty() {
        let mut names: Vec<String> = same.iter().take(5).map(|s| format!("{}/{}", s.org, s.project)).collect();
        let last = names.pop().unwrap_or_default();
        let list = if names.is_empty() { last } else { format!("{} or {last}", names.join(", ")) };
        message.push_str(&format!(". Did you mean {list}?"));
        return Ok(Err(message));
    }
    let closest = closest(wanted, seen.into_iter().map(|s| (s.org, s.project)).collect());
    if !closest.is_empty() {
        message.push_str(". Projects you can see: ");
        message.push_str(&closest.join(", "));
    }
    Ok(Err(message))
}

/// Up to five `org/project` names, ranked against the one wanted.
fn closest(wanted: &str, mut seen: Vec<(String, String)>) -> Vec<String> {
    let (org, project) = wanted.split_once('/').unwrap_or(("", wanted));
    seen.sort_by_key(|(o, p)| (p != project, o != org, format!("{o}/{p}")));
    seen.into_iter().take(5).map(|(o, p)| format!("{o}/{p}")).collect()
}

/// The project's build `build` (a number or an id), or the refusal naming its newest ([`no_build`]).
pub(crate) async fn build_in(
    project: &crate::models::Project,
    build: &str,
) -> Result<Result<crate::models::Build, String>, rmcp::ErrorData> {
    match crate::domain::builds::find_by_ref(project.id, build).await.map_err(super::internal)? {
        Some(found) => Ok(Ok(found)),
        None => Ok(Err(no_build(project, build).await)),
    }
}

/// Why a build isn't in the project: its newest build's number, so a build CI hasn't made yet reads as that and not
/// as a wrong project (12 Dec 2026: `#5703` asked for while the newest was `#5701`). Whatever goes wrong reading it,
/// the plain refusal.
pub(crate) async fn no_build(project: &crate::models::Project, build: impl std::fmt::Display) -> String {
    let id = project.id;
    let newest: Option<i64> =
        db::query!("SELECT max(number) FROM builds WHERE project_id = {id}").scalar().await.ok().flatten();
    match newest {
        Some(n) => format!("no build {build} in this project: its newest is #{n}"),
        None => format!("no build {build} in this project: it has no builds yet"),
    }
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
    fn a_repository_is_matched_as_its_forge_names_it() {
        assert!(is_repository("https://github.com/DocSpring/visualci", "docspring/visualci"));
        assert!(is_repository("https://github.com/DocSpring/visualci.git", "DocSpring/visualci.git"));
        assert!(is_repository("https://gitlab.com/group/sub/repo/", "group/sub/repo"));
        assert!(!is_repository("https://github.com/DocSpring/visualci-journeys", "docspring/visualci"));
        assert!(!is_repository("https://github.com/other/docspring/visualci2", "docspring/visualci"));
        assert!(!is_repository("https://github.com/DocSpring/visualci", ""));
        assert!(!is_repository("https://github.com/DocSpring/visualci", "visualci"));
        assert!(!is_repository("https://gitlab.com/group/sub/repo", "sub/repo"));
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
