//! Creates or updates a build's check on its forge (a GitHub check run). The check stays `in_progress` while changes
//! wait for review (the merge is blocked when the check is required) and completes when the build is approved,
//! rejected or unchanged.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    controllers::api::BuildResponse,
    forge::{Check, Forge},
    models::{_entities::organizations, builds, projects},
    settings::Settings,
};

pub struct CheckWorker {
    pub ctx: AppContext,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct CheckWorkerArgs {
    pub build_id: i64,
}

/// The check's status, conclusion and title for a build.
pub fn check_state(
    build: &builds::Model,
    project: &projects::Model,
    superseded_by: Option<i32>,
) -> (String, Option<String>, String) {
    let stats = build.stats();
    let changes = stats.changes();
    let done = |c: &str, t: String| ("completed".to_string(), Some(c.to_string()), t);
    match (build.state.as_str(), build.conclusion.as_deref(), build.review_state.as_str()) {
        // A build that failed as a whole (abandoned, out of credits, nothing sent) says why in its first sentence.
        ("failed", _, _) | (_, Some("failed"), _) if stats.failed == 0 && build.error.is_some() => {
            let why = build.error.as_deref().and_then(|e| e.split(", so ").next()).unwrap_or("Build failed");
            done("failure", why.chars().take(120).collect())
        }
        ("failed", _, _) | (_, Some("failed"), _) => {
            let n = stats.failed.max(1);
            done("failure", format!("{n} {} failed", if n == 1 { "snapshot" } else { "snapshots" }))
        }
        ("completed", Some("unchanged"), _) => done("success", format!("{} snapshots unchanged", stats.total)),
        ("completed", _, "approved" | "auto_approved") => done("success", format!("{changes} changes approved")),
        ("completed", _, "rejected") => done("failure", format!("{changes} changes rejected")),
        // A later build's review covered this one's changes.
        ("completed", _, "superseded") => {
            done("neutral", superseded_by.map_or_else(|| "Superseded".to_string(), |n| format!("Superseded by #{n}")))
        }
        // Its pull request was closed without merging, or its branch deleted.
        ("completed", _, "closed") => done("neutral", "Closed without review".to_string()),
        ("completed", _, _) if build.mode == "local" => done("neutral", format!("{changes} changes (local run)")),
        ("completed", _, _) if build.settings(project).ci_mode() == "strict" => {
            done("failure", format!("{changes} changes to review"))
        }
        ("completed", _, _) => ("in_progress".to_string(), None, format!("{changes} changes waiting for review")),
        _ => ("in_progress".to_string(), None, "Processing".to_string()),
    }
}

#[async_trait]
impl BackgroundWorker<CheckWorkerArgs> for CheckWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: CheckWorkerArgs) -> Result<()> {
        let db = &self.ctx.db;
        let settings = Settings::from_context(&self.ctx)?;
        let build = builds::Model::find_by_id(db, args.build_id).await?;
        let project = projects::Model::find_by_id(db, build.project_id).await?;
        let Some((forge, repository, installation)) = Forge::for_project(db, &settings, &project).await? else {
            return Ok(());
        };
        if build.mode != "ci" {
            return Ok(());
        }
        let org_slug = organizations::Entity::find_by_id(project.organization_id)
            .one(db)
            .await?
            .map(|o| o.slug)
            .unwrap_or_default();
        let response = BuildResponse::new(&build, &project, &org_slug, &settings);
        let superseded_by = match build.superseded_by_build_id {
            Some(id) => builds::Model::find_by_id(db, id).await.ok().map(|b| b.number),
            None => None,
        };
        let (status, conclusion, title) = check_state(&build, &project, superseded_by);
        let stats = build.stats();
        let mut summary = format!(
            "{} unchanged, {} changed, {} added, {} removed, {} ignored, {} failed.\n\n[Review build #{}]({})",
            stats.unchanged,
            stats.changed,
            stats.added,
            stats.removed,
            stats.ignored,
            stats.failed,
            build.number,
            response.url
        );
        // Who reviewed it: an agent for its person reads as the agent, never as the person's own review.
        if let Some(r) = crate::models::reviews::shown(db, build.id, 1).await?.into_iter().next() {
            let mut line = r.line();
            if let Some(c) = line.get_mut(..1) {
                c.make_ascii_uppercase();
            }
            summary.push_str(&format!("\n\n{line}."));
            if let Some(note) = &r.note {
                summary.push_str(&format!(" {note}"));
            }
        }
        // What changed, computed from the comparison.
        if let Some(line) = crate::summary::summary_line(db, &build).await? {
            summary = format!("{line}\n\n{summary}");
        }
        if status == "in_progress" && build.state == "completed" {
            summary = format!("{summary}\n\n{}", review_hint(&org_slug, &project.slug, build.number));
        }
        let check = Check {
            // One check per suite: "VisualCI" for the default build name, "VisualCI: pdf" for `--name pdf`.
            name: check_name(&build.name),
            head_sha: build.commit_sha.clone(),
            status,
            conclusion,
            details_url: response.url.clone(),
            title,
            summary,
        };
        let id = forge.report_check(&repository, &installation, build.forge_check_id.as_deref(), &check).await?;
        if build.forge_check_id.as_deref() != Some(id.as_str()) {
            let mut active = build.into_active_model();
            active.forge_check_id = Set(Some(id));
            active.update(db).await?;
        }
        Ok(())
    }
}

/// How to review a build whose check is waiting: over MCP for an agent, on the build's page for a person.
pub fn review_hint(org: &str, project: &str, number: i32) -> String {
    format!(
        "**To review:** an agent with VisualCI's MCP server calls `get_build` (project `{org}/{project}`, build {number}), \
         opens each change with `get_snapshot`, and approves the changes that were meant with `review`; for a change \
         that wasn't, it fixes the code and pushes again. A person reviews on the build's page. This check turns green \
         once the changes are approved."
    )
}

/// The check's name for a suite: "VisualCI" for the default build name, "VisualCI: pdf" for `--name pdf`. A
/// repository with several suites gets one check each, which branch protection can require by name.
pub fn check_name(build_name: &str) -> String {
    if build_name == "default" { "VisualCI".to_string() } else { format!("VisualCI: {build_name}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_hint_names_the_project_and_build() {
        let hint = review_hint("acme", "web", 42);
        assert!(hint.contains("`get_build` (project `acme/web`, build 42)"), "{hint}");
        assert!(hint.contains("`review`"), "{hint}");
    }
}
