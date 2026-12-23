//! The MCP server's tools ([`super::VisualCi`]), part of them: who the token belongs to, and what's next (`whoami`),
//! the first call of an agent's session. It stays short (sc-11695): the person's GitHub installations once, not once
//! per organization, a count of each organization's projects with at most [`MAX_NAMES`] names, and the project for
//! the repository the agent is working in, or how to add it.

use super::*;
use schemars::JsonSchema;
use serde::Deserialize;

/// The most project names `whoami` lists for one organization: `get_organization` lists them all.
const MAX_NAMES: usize = 20;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WhoamiArgs {
    /// The repository you're working in, as `owner/name` or its URL: the answer says which project it is, or how to
    /// add it.
    #[serde(default)]
    pub repository: Option<String>,
    /// The VisualCI tool names your MCP client lists (bare or prefixed, like `mcp__visualci__get_build`): the answer
    /// names any the server has that your list lacks.
    #[serde(default)]
    pub tools: Option<Vec<String>>,
}

#[tool_router(router = whoami_tools, vis = "pub(super)")]
impl VisualCi {
    #[tool(
        description = "Who this token belongs to and how it reached VisualCI (`via`); the organizations it can reach, each with its project count, up to 20 project names and its setup checklist (`setup`: when `next` is `install_github_app`, send the person to `install_url`; for `add_gitlab_project` or `add_forgejo_project`, to `gitlab_url` or `forgejo_url`); the person's GitHub App installations; up to 10 builds waiting for a review; and `server_tools`. Pass `repository` (`owner/name`) for its project, or how to add it, and `tools` (your client's VisualCI tool names) to learn which newer tools it lacks.",
        annotations(title = "Who am I", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn whoami(
        &self,
        Parameters(args): Parameters<WhoamiArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let via = Self::via_json(&rc);
        let server_tools = super::tool_dates::report(args.tools.as_deref());
        match principal_of(&rc) {
            Some(Principal::User { user, .. }) => {
                let mut orgs = Vec::new();
                let mut reachable = Vec::new();
                let mut installations = None;
                for org in Self::organizations_of(user.id).await? {
                    let role = Self::role_of(org.id, user.id).await?.map(Role::as_str);
                    let projects = Self::projects_of(org.id).await?;
                    let mut setup = crate::auth::setup::for_agents(org.id, Some(user.pid)).await.map_err(internal)?;
                    // The person's installations are the same in every organization's checklist: once, at the top
                    if let Some(fields) = setup.as_object_mut() {
                        let theirs = fields.remove("installations");
                        installations = installations.or(theirs);
                    }
                    // Out of credits: why builds aren't compared, and what fixes it.
                    let blocked = domain::credits::blocked(&org, &app_url(), None).await.map_err(internal)?;
                    let mut entry = json!({
                        "slug": org.slug, "name": org.name, "role": role, "project_count": projects.len(),
                        "projects": project_names(&org.slug, &projects), "setup": setup, "blocked": blocked,
                    });
                    if projects.len() > MAX_NAMES {
                        entry["more_projects"] = json!(format!("get_organization lists all {}", projects.len()));
                    }
                    reachable.extend(projects.iter().cloned());
                    orgs.push((org, entry, projects));
                }
                // An argument that names no repository says so, rather than leaving `repository` out
                let repository = args.repository.as_deref().map(|given| match repository_name(given) {
                    Some(name) => for_repository(&name, &orgs),
                    None => json!({ "given": given, "error": "give owner/name, a URL or a git remote" }),
                });
                let waiting = Self::waiting_for_review(&reachable, Some(user.id)).await?;
                let user_id = user.id;
                let identities: Vec<serde_json::Value> =
                    db::query!("SELECT forge, login FROM identities WHERE user_id = {user_id} ORDER BY id")
                        .select()
                        .await
                        .map_err(internal)?
                        .iter()
                        .map(|r| {
                            json!({ "forge": r.try_get::<String>("forge").ok(), "login": r.try_get::<String>("login").ok() })
                        })
                        .collect();
                let organizations: Vec<_> = orgs.into_iter().map(|(_, e, _)| e).collect();
                let mut out = json!({
                    "kind": "user", "name": user.name, "email": user.email, "identities": identities,
                    "organizations": organizations, "installations": installations.unwrap_or_else(|| json!([])),
                    "waiting_for_review": waiting, "via": via, "server_tools": server_tools,
                });
                if let Some(repository) = repository {
                    out["repository"] = repository;
                }
                let threads = Self::open_threads(&reachable).await?;
                if !threads.is_empty() {
                    // Branches where someone asked something: an open thread blocks approving its snapshot.
                    out["open_comment_threads"] = json!(threads);
                }
                // Nothing sent yet: point at the public demo, so the first look is a real review.
                if let Some(demo) = Self::demo_if_new(&reachable).await? {
                    out["demo"] = demo;
                }
                Ok(structured(out))
            }
            Some(Principal::Project { project_id, .. }) => {
                let p = Project::find_or_fail(project_id).await.map_err(internal)?;
                let org = Self::organization_of(&p).await?;
                let waiting = Self::waiting_for_review(std::slice::from_ref(&p), None).await?;
                let threads = Self::open_threads(std::slice::from_ref(&p)).await?;
                let blocked = domain::credits::blocked(&org, &app_url(), Some(domain::credits::Spender::of(&p)))
                    .await
                    .map_err(internal)?;
                Ok(structured(json!({
                    "kind": "project", "project": format!("{}/{}", org.slug, p.slug), "waiting_for_review": waiting,
                    "open_comment_threads": threads, "blocked": blocked, "via": via, "server_tools": server_tools,
                })))
            }
            None => Ok(tool_error("missing token")),
        }
    }
}

/// An organization's first [`MAX_NAMES`] project names, `org/project`.
fn project_names(org: &str, projects: &[Project]) -> Vec<String> {
    projects.iter().take(MAX_NAMES).map(|p| format!("{org}/{}", p.slug)).collect()
}

/// `owner/name` from what an agent passes: `owner/name`, a web address or a git remote, lower-cased. `None` when it
/// isn't one.
fn repository_name(given: &str) -> Option<String> {
    let path = given.trim().trim_end_matches('/').trim_end_matches(".git");
    // A remote like git@github.com:owner/name has its path after the colon
    let path = path.rsplit_once(':').filter(|(_, p)| !p.starts_with("//")).map_or(path, |(_, p)| p);
    let mut parts = path.rsplit('/');
    let (name, owner) = (parts.next()?, parts.next()?);
    (!name.is_empty() && !owner.is_empty()).then(|| format!("{owner}/{name}").to_lowercase())
}

/// The project for the repository `name` (`owner/name`), or how to add it: through Add repositories in the organization
/// whose GitHub installation is on `owner`, else the only one.
fn for_repository(name: &str, orgs: &[(Organization, serde_json::Value, Vec<Project>)]) -> serde_json::Value {
    for (org, _, projects) in orgs {
        let found =
            projects.iter().find(|p| p.repository_url.as_deref().and_then(repository_name).as_deref() == Some(name));
        if let Some(p) = found {
            return json!({ "name": name, "project": format!("{}/{}", org.slug, p.slug) });
        }
    }
    let owner = name.split('/').next().unwrap_or_default();
    let entries: Vec<&serde_json::Value> = orgs.iter().map(|(_, e, _)| e).collect();
    let on_owner = |e: &&&serde_json::Value| {
        e["setup"]["github"].as_array().is_some_and(|g| {
            g.iter().any(|i| i["account_login"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(owner)))
        })
    };
    let org = entries.iter().find(on_owner).or(if entries.len() == 1 { entries.first() } else { None });
    let how = match org.and_then(|e| e["slug"].as_str()) {
        Some(slug) => format!(
            "It isn't a VisualCI project yet. In GitHub Actions, its first run with VisualCI's action makes the \
             project: set the workflow up (get_skill visualci-github-actions). Elsewhere, ask the person to pick it \
             under Add repositories ({}/{slug}/repositories), which makes the project and links it to the repository. \
             Not on GitHub: create_project, then update_project with repository_url.",
            app_url()
        ),
        None => "It isn't a VisualCI project yet, and no organization here has the GitHub App on its owner: send the \
                 person to an organization's setup.install_url, or create_project, then update_project with \
                 repository_url."
            .to_string(),
    };
    json!({ "name": name, "project": null, "next": "add_repository", "how": how })
}

#[cfg(test)]
mod tests {
    use super::repository_name;

    #[test]
    fn a_repository_is_named_from_a_name_an_address_or_a_remote() {
        for given in [
            "acme/web",
            "Acme/Web",
            "https://github.com/acme/web",
            "https://github.com/acme/web/",
            "https://github.com/acme/web.git",
            "git@github.com:acme/web.git",
            "ssh://git@github.com/acme/web",
        ] {
            assert_eq!(repository_name(given).as_deref(), Some("acme/web"), "{given}");
        }
        assert_eq!(repository_name("web"), None);
        assert_eq!(repository_name("/web"), None);
    }
}
