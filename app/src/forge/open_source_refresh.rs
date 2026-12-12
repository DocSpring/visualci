//! Checking a project's repository again in a queued job ([`RefreshOpenSource`]): reading a licence GitHub can't name
//! takes its file, the repository's tree and up to six licence texts, more GitHub calls than a request may make
//! (`calls`). 6 Dec 2026: four `repository` edits ran it inside the webhook's request and went over its budget.

use laravel::queue::{Queueable, job};

use crate::config::GithubApp;

/// Check one project's repository again ([`super::open_source::refresh`]).
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RefreshOpenSource {
    pub project_id: i64,
}

#[job]
impl RefreshOpenSource {
    async fn handle(self) -> laravel::Result<()> {
        // A gitlab.com project's check needs no GitHub App
        let app = laravel::config().get::<GithubApp>().cloned();
        let refresh = super::open_source::refresh_project(app.as_ref(), self.project_id);
        super::calls::in_job("RefreshOpenSource", refresh).await?;
        Ok(())
    }
}

/// Whether `url` is the repository `project` already links, which isn't linked again. A GitHub repository's visibility
/// and licence are then checked again in a queued job: linking it again is how a person asks for that. (A GitLab
/// project's are checked by the hourly GitLab sync, and a gitlab.com project's licence daily, sc-12722.)
///
/// # Errors
/// When the job can't be queued.
pub async fn same_link(project: &crate::models::Project, url: &str) -> laravel::Result<bool> {
    // A link a sync lost (`link_lost`) links again when its repository is saved as it was
    if project.repository_url.as_deref() != Some(url.trim()) || project.link_lost.is_some() {
        return Ok(false);
    }
    if project.forge.as_deref().is_none_or(|f| f == "github") {
        RefreshOpenSource { project_id: project.id }.dispatch().await?;
    }
    Ok(true)
}
