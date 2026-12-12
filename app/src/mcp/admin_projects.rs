//! The admin server's tools for projects (sc-12746): finding them across every organization by forge, visibility,
//! open source status, repository and last build, and asking the forge again about one project's repository.
//!
//! There's no tool that makes a project public: a project's visibility follows its repository's (sc-12351,
//! [`crate::forge::visibility`]), and the next check would undo it. `recheck_project` asks now instead.

use super::*;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListProjectsArgs {
    /// Only projects on this forge: `github`, `gitlab`, `forgejo`, or `none` for projects with no repository linked.
    pub forge: Option<String>,
    /// Only public projects (true) or private ones (false).
    pub public: Option<bool>,
    /// Only projects in the open source pool (true) or out of it (false).
    pub open_source: Option<bool>,
    /// Only projects whose linked repository's URL contains this (`gitlab.com/`, `acme/web`), any case.
    pub repository: Option<String>,
    /// Only projects with a build in the last this many days.
    pub built_within_days: Option<i32>,
    /// How many, newest project first (default 50, at most 200).
    pub limit: Option<i64>,
    /// The next page: an answer's `next_after`.
    pub after: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecheckProjectArgs {
    /// `org/project`.
    pub project: String,
    /// Why, for the audit log.
    pub reason: String,
}

/// The forges `list_projects` filters by.
const FORGES: &[&str] = &["github", "gitlab", "forgejo", "none"];

#[tool_router(router = project_tools, vis = "pub(super)")]
impl VisualCiAdmin {
    #[tool(
        description = "Projects across every organization, newest first, filtered by forge (`none` for no repository), public, open source, part of the repository URL, and a build in the last days. Each with its repository, visibility, open source status and latest build. Pages with after.",
        annotations(title = "List projects", read_only_hint = true, open_world_hint = false)
    )]
    async fn list_projects(&self, Parameters(a): Parameters<ListProjectsArgs>) -> Result<CallToolResult, ErrorData> {
        let forge = a.forge.as_deref().map(str::trim).filter(|f| !f.is_empty()).map(str::to_ascii_lowercase);
        if let Some(f) = &forge
            && !FORGES.contains(&f.as_str())
        {
            return Ok(tool_error(format!("forge is one of {}, not {f:?}", FORGES.join(", "))));
        }
        let no_repository = forge.as_deref() == Some("none");
        let forge = forge.filter(|f| f != "none");
        let repository = a.repository.as_deref().map(str::trim).filter(|r| !r.is_empty()).map(|r| {
            let escaped = r.to_ascii_lowercase().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            format!("%{escaped}%")
        });
        let days = a.built_within_days.map(|d| d.max(1));
        let limit = a.limit.unwrap_or(50).clamp(1, 200);
        let after = a.after.unwrap_or(i64::MAX);
        let (public, open_source) = (a.public, a.open_source);
        let rows = db::query!(
            "SELECT p.id, json_build_object('project', o.slug || '/' || p.slug, 'forge', p.forge, \
               'repository_url', p.repository_url, 'public', p.public, 'open_source', p.open_source, \
               'open_source_note', p.open_source_note, 'forge_app_installed', p.forge_installation IS NOT NULL, \
               'repository_checked_at', to_char(p.repository_checked_at AT TIME ZONE 'UTC', {TIME}), \
               'created_at', to_char(p.created_at AT TIME ZONE 'UTC', {TIME}), \
               'latest_build', (SELECT json_build_object('number', b.number, 'name', b.name, 'state', b.state, \
                   'branch', b.branch, 'created_at', to_char(b.created_at AT TIME ZONE 'UTC', {TIME})) \
                 FROM builds b WHERE b.project_id = p.id ORDER BY b.id DESC LIMIT 1))::text AS j \
             FROM projects p JOIN organizations o ON o.id = p.organization_id \
             WHERE p.deleted_at IS NULL AND p.id < {after} \
               AND (CAST({forge} AS text) IS NULL OR p.forge = {forge}) \
               AND (NOT {no_repository} OR p.repository_url IS NULL) \
               AND (CAST({public} AS boolean) IS NULL OR p.public = {public}) \
               AND (CAST({open_source} AS boolean) IS NULL OR p.open_source = {open_source}) \
               AND (CAST({repository} AS text) IS NULL OR lower(p.repository_url) LIKE {repository}) \
               AND (CAST({days} AS integer) IS NULL OR EXISTS (SELECT 1 FROM builds b WHERE b.project_id = p.id \
                 AND b.created_at > now() - make_interval(days => {days}))) \
             ORDER BY p.id DESC LIMIT {limit}"
        )
        .select()
        .await
        .map_err(internal)?;
        let last = rows.last().map(|r| r.try_get::<i64>("id")).transpose().map_err(internal)?;
        let projects = json_rows(&rows)?;
        let mut answer = json!({ "projects": projects });
        if i64::try_from(rows.len()).unwrap_or(0) == limit
            && let Some(last) = last
        {
            answer["next_after"] = json!(last);
        }
        Ok(structured(answer))
    }

    #[tool(
        description = "Ask the forge again now about one project's repository: whether it's public (the project follows it) and whether its licence is OSI-approved (the open source pool). For GitHub and gitlab.com projects; the same check the hourly and daily checks make. Answers public and open source before and after, with what the forge said. Needs a reason.",
        annotations(
            title = "Recheck a project's repository",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn recheck_project(
        &self,
        Parameters(a): Parameters<RecheckProjectArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Some(e) = no_reason(&a.reason) {
            return Ok(e);
        }
        let Some((org_slug, project_slug)) = a.project.split_once('/') else {
            return Ok(tool_error("name the project as `org/project`"));
        };
        let Some(before) = crate::http::api::project_by_slugs(org_slug, project_slug).await.map_err(internal)? else {
            return Ok(tool_error(format!("no project {}", a.project)));
        };
        let Some(url) = before.repository_url.clone() else {
            return Ok(tool_error(format!("{} isn't linked to a repository: there's nothing to ask", a.project)));
        };
        let github = laravel::config().get::<crate::config::GithubApp>().cloned();
        let gitlab_com =
            laravel::config().get::<crate::config::Gitlab>().map(|g| g.url.trim_end_matches('/').to_string());
        let checkable = match before.forge.as_deref() {
            None | Some("github") => github.is_some(),
            Some("gitlab") => gitlab_com.is_some_and(|base| url.starts_with(&format!("{base}/"))),
            Some(_) => false,
        };
        if !checkable {
            return Ok(tool_error(format!(
                "{} is on {} ({url}): recheck_project asks GitHub and gitlab.com only. A self-managed GitLab's or \
                 Forgejo's projects are checked by their hourly sync",
                a.project,
                before.forge.as_deref().unwrap_or("an unknown forge")
            )));
        }
        crate::forge::open_source::refresh_project(github.as_ref(), before.id).await.map_err(internal)?;
        let after = crate::models::Project::find_or_fail(before.id).await.map_err(internal)?;
        let id = after.id;
        let failed: Option<bool> =
            db::query!("SELECT repository_check_failed_since IS NOT NULL FROM projects WHERE id = {id}")
                .scalar()
                .await
                .map_err(internal)?;
        if failed == Some(true) {
            return Ok(tool_error(format!(
                "the forge didn't answer about {url}, so {} keeps what it had (the server log says why); the regular \
                 checks try again after a backoff",
                a.project
            )));
        }
        let side = |p: &crate::models::Project| json!({ "public": p.public, "open_source": p.open_source });
        Ok(structured(json!({
            "project": a.project,
            "repository_url": url,
            "before": side(&before),
            "after": side(&after),
            "forge_said": {
                "repository_public": after.repository_public,
                "note": after.open_source_note,
            },
        })))
    }
}
