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
        let Some(app) = laravel::config().get::<GithubApp>().cloned() else { return Ok(()) };
        super::calls::in_job("RefreshOpenSource", super::open_source::refresh(&app, self.project_id)).await?;
        Ok(())
    }
}

/// Whether `url` is the GitHub repository `project` already links. If it is, its visibility and licence are checked
/// again in a queued job: linking it again is how a person asks for that. (A GitLab project's are checked with
/// sc-8634.)
///
/// # Errors
/// When the job can't be queued.
pub async fn same_link(project: &crate::models::Project, url: &str) -> laravel::Result<bool> {
    let github = project.forge.as_deref().is_none_or(|f| f == "github");
    if !github || project.repository_url.as_deref() != Some(url.trim()) {
        return Ok(false);
    }
    RefreshOpenSource { project_id: project.id }.dispatch().await?;
    Ok(true)
}
