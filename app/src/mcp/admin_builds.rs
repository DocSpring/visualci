//! The admin server's tools for builds: re-running a stuck one, and settling finished ones again against today's
//! tolerance ([`crate::domain::retolerate`]).

use super::*;
use crate::models::{Build, Project};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RerunArgs {
    /// `org/project`.
    pub project: String,
    /// The build's number.
    pub build: i32,
    /// Why, for the audit log.
    pub reason: String,
}
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RetolerateArgs {
    /// `org/project`. Leave out for every project's builds waiting for a review.
    pub project: Option<String>,
    /// The build's number (needs `project`). Leave out for every build of the project waiting for a review.
    pub build: Option<i32>,
    /// Only say what would change.
    #[serde(default)]
    pub dry_run: bool,
    /// For a batch: start after this build (an answer's `next_after`).
    pub after: Option<i64>,
    /// Why, for the audit log.
    pub reason: String,
}

/// The most builds one `retolerate_build` call checks: a batch that hits it answers `next_after`, to go on from.
const MOST_BUILDS: i64 = 200;

#[tool_router(router = build_tools, vis = "pub(super)")]
impl VisualCiAdmin {
    #[tool(
        description = "Process a build again that's stuck processing (its worker died): still processing over 30 minutes after it was finalized. Needs a reason.",
        annotations(
            title = "Re-run a stuck build",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn rerun_build(&self, Parameters(a): Parameters<RerunArgs>) -> Result<CallToolResult, ErrorData> {
        if let Some(e) = no_reason(&a.reason) {
            return Ok(e);
        }
        let Some((org_slug, project_slug)) = a.project.split_once('/') else {
            return Ok(tool_error("name the project as `org/project`"));
        };
        let Some(project) = crate::http::api::project_by_slugs(org_slug, project_slug).await.map_err(internal)? else {
            return Ok(tool_error(format!("no project {}", a.project)));
        };
        let Some(build) = Build::query()
            .filter(Build::project_id.eq(project.id))
            .filter(Build::number.eq(a.build))
            .first()
            .await
            .map_err(internal)?
        else {
            return Ok(tool_error(format!("no build {} in {}", a.build, a.project)));
        };
        if build.state != "processing" {
            return Ok(tool_error(format!(
                "only a build stuck processing can be re-run; build {} is {}",
                a.build, build.state
            )));
        }
        // Stuck as recent_failures counts it: still processing over 30 minutes after it was finalized.
        let build_id = build.id;
        let stuck: Option<bool> =
            db::query!("SELECT finalized_at < now() - interval '30 minutes' FROM builds WHERE id = {build_id}")
                .scalar()
                .await
                .map_err(internal)?;
        if stuck != Some(true) {
            return Ok(tool_error(format!(
                "build {} is still processing normally (finalized under 30 minutes ago); re-run it only once it's \
                 stuck",
                a.build
            )));
        }
        crate::jobs::process_build::ProcessBuild { build_id: build.id }.dispatch().await.map_err(internal)?;
        Ok(structured(json!({ "project": a.project, "build": a.build, "queued": true })))
    }

    #[tool(
        description = "Settle finished builds again against today's tolerance (max_changed, and the 4 px default for screenshots): each changed page whose stored diff the tolerance now allows becomes within_tolerance, with no image work, and a build left with no changes concludes unchanged and needs no review. Only completed builds still waiting for a review; a reviewed build's decision stands. One build (project and build), a project's (project), or every project's (neither). A batch checks at most 200 builds, oldest first: when it answers next_after, call again with after set to it. dry_run says what would change. Needs a reason.",
        annotations(
            title = "Settle builds again against today's tolerance",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn retolerate_build(&self, Parameters(a): Parameters<RetolerateArgs>) -> Result<CallToolResult, ErrorData> {
        if let Some(e) = no_reason(&a.reason) {
            return Ok(e);
        }
        let project = match a.project.as_deref().map(|p| p.split_once('/').ok_or(p)) {
            None => None,
            Some(Err(_)) => return Ok(tool_error("name the project as `org/project`")),
            Some(Ok((org, slug))) => match crate::http::api::project_by_slugs(org, slug).await.map_err(internal)? {
                Some(project) => Some(project),
                None => return Ok(tool_error(format!("no project {org}/{slug}"))),
            },
        };
        let project_id = project.as_ref().map(|p| p.id);
        let builds: Vec<i64> = match (a.build, project_id) {
            (Some(_), None) => return Ok(tool_error("a build number needs its project")),
            (Some(number), Some(pid)) => {
                let Some(build) = Build::query()
                    .filter(Build::project_id.eq(pid) & Build::number.eq(number))
                    .first()
                    .await
                    .map_err(internal)?
                else {
                    return Ok(tool_error(format!("no build {number} in that project")));
                };
                vec![build.id]
            }
            (None, pid) => {
                crate::domain::retolerate::pending(pid, a.after.unwrap_or(0), MOST_BUILDS).await.map_err(internal)?
            }
        };
        let single = a.build.is_some();
        let mut settled = Vec::new();
        for id in &builds {
            let build = Build::find_or_fail(*id).await.map_err(internal)?;
            let project = Project::find_or_fail(build.project_id).await.map_err(internal)?;
            let number = build.number;
            match crate::domain::retolerate::apply(&project, build, a.dry_run).await.map_err(internal)? {
                Err(why) if single => return Ok(tool_error(why)),
                Err(_) => {}
                Ok(s) if s.pages == 0 => {}
                Ok(s) => {
                    if !a.dry_run {
                        let build = Build::find_or_fail(*id).await.map_err(internal)?;
                        VisualCi::changed(&build).await?;
                    }
                    let pid = project.id;
                    let name: Option<String> = db::query!(
                        "SELECT o.slug || '/' || p.slug FROM projects p \
                         JOIN organizations o ON o.id = p.organization_id WHERE p.id = {pid}"
                    )
                    .scalar()
                    .await
                    .map_err(internal)?;
                    settled.push(json!({ "project": name, "build": number, "settled": s }));
                }
            }
        }
        // A full batch may have more after it: builds whose changes are real stay pending, so the next call starts
        // past the last one checked rather than at the oldest again.
        let full = !single && i64::try_from(builds.len()).unwrap_or(i64::MAX) >= MOST_BUILDS;
        let next_after = if full { builds.last().copied() } else { None };
        Ok(structured(
            json!({ "checked": builds.len(), "dry_run": a.dry_run, "builds": settled, "next_after": next_after }),
        ))
    }
}
