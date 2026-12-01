//! Creates or updates a build's GitHub check run. The check stays `in_progress` while changes wait for review (the
//! merge is blocked when the check is required) and completes when the build is approved, rejected or unchanged.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    controllers::api::BuildResponse,
    github::{self, CheckOutput, CheckRun},
    models::{_entities::organizations, builds, projects},
    settings::Settings,
};

pub struct GithubCheckWorker {
    pub ctx: AppContext,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct GithubCheckWorkerArgs {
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
        ("failed", _, _) | (_, Some("failed"), _) => {
            done("failure", format!("{} snapshots failed", stats.failed.max(1)))
        }
        ("completed", Some("unchanged"), _) => done("success", format!("{} snapshots unchanged", stats.total)),
        ("completed", _, "approved" | "auto_approved") => done("success", format!("{changes} changes approved")),
        ("completed", _, "rejected") => done("failure", format!("{changes} changes rejected")),
        // A later build's review covered this one's changes.
        ("completed", _, "superseded") => {
            done("neutral", superseded_by.map_or_else(|| "Superseded".to_string(), |n| format!("Superseded by #{n}")))
        }
        ("completed", _, _) if build.mode == "local" => done("neutral", format!("{changes} changes (local run)")),
        ("completed", _, _) if build.settings(project).ci_mode() == "strict" => {
            done("failure", format!("{changes} changes to review"))
        }
        ("completed", _, _) => ("in_progress".to_string(), None, format!("{changes} changes waiting for review")),
        _ => ("in_progress".to_string(), None, "Processing".to_string()),
    }
}

#[async_trait]
impl BackgroundWorker<GithubCheckWorkerArgs> for GithubCheckWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: GithubCheckWorkerArgs) -> Result<()> {
        let db = &self.ctx.db;
        let settings = Settings::from_context(&self.ctx)?;
        let Some(github_settings) = settings.github.clone() else {
            return Ok(());
        };
        let build = builds::Model::find_by_id(db, args.build_id).await?;
        let project = projects::Model::find_by_id(db, build.project_id).await?;
        let (Some(repo), Some(installation_id)) = (project.github_repo.clone(), project.github_installation_id) else {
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
        // What changed, computed from the comparison.
        if let Some(line) = crate::summary::summary_line(db, &build).await? {
            summary = format!("{line}\n\n{summary}");
        }
        let check = CheckRun {
            // One check per suite: "VisualCI" for the default build name, "VisualCI: pdf" for `--name pdf`.
            name: check_name(&build.name),
            head_sha: build.commit_sha.clone(),
            status,
            conclusion,
            details_url: response.url.clone(),
            output: CheckOutput { title, summary },
        };
        let token = github::installation_token(&github_settings, installation_id).await?;
        let id = github::upsert_check_run(&token, &repo, build.github_check_run_id, &check).await?;
        if build.github_check_run_id != Some(id) {
            let mut active = build.into_active_model();
            active.github_check_run_id = Set(Some(id));
            active.update(db).await?;
        }
        Ok(())
    }
}

/// The GitHub check's name for a suite: "VisualCI" for the default build name, "VisualCI: pdf" for `--name pdf`. A
/// repository with several suites gets one check each, which branch protection can require by name.
pub fn check_name(build_name: &str) -> String {
    if build_name == "default" { "VisualCI".to_string() } else { format!("VisualCI: {build_name}") }
}
