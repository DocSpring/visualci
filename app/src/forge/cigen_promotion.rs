//! Promotion on merge for cigen's pass-record store (sc-9205, `domain::cigen_store`): when a pull request merges into
//! its repository's default branch, the passes its runs recorded become trusted, so main doesn't run again the tree
//! the pull request just tested. cigen's spec is "Promotion on merge" in its `internal_docs/DIRECTION.md`.
//!
//! A pull request's runs test its merge ref (`refs/pull/7/merge`), and each pass holds the test merge commit its token
//! was for. The merge GitHub makes is a new commit, but its tree is the tested commit's when main hasn't moved since
//! (a squash or rebase merge too). So a pass is copied into trusted only when its commit's tree equals the merge
//! commit's tree. When main moved, the trees differ and nothing is copied.
//!
//! The webhook ([`super::webhooks`]) queues [`PromoteCigenPasses`] with one query and no GitHub calls, and only when the
//! pull request's scope holds passes. The job asks GitHub for the trees through the installation that sent the
//! delivery. Any failure promotes nothing: main then runs the jobs and records its own passes.

use laravel::config::Section;
use laravel::queue::{Queueable, job};
use serde_json::Value;

use super::github_app;
use crate::config::GithubApp;
use crate::domain::cigen_store::{self as store, Settings};

/// The most tested commits of one pull request compared with its merge: the newest runs.
pub const TESTED_COMMITS: i64 = 3;

/// Copy a merged pull request's passes into trusted ([`promote`]).
#[derive(Queueable, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PromoteCigenPasses {
    pub repository_id: i64,
    pub number: i64,
    pub installation: String,
    /// The default branch it merged into.
    pub branch: String,
    pub merge_commit: String,
}

impl PromoteCigenPasses {
    /// The promotion a `pull_request` delivery asks for: one that merged into its repository's default branch,
    /// through an installation of the App. `None` for anything else.
    #[must_use]
    pub fn read(event: &Value) -> Option<Self> {
        let (pr, repository) = (&event["pull_request"], &event["repository"]);
        let branch = repository["default_branch"].as_str().filter(|b| !b.is_empty())?;
        if pr["merged"] != true || pr["base"]["ref"].as_str() != Some(branch) {
            return None;
        }
        let merge_commit = pr["merge_commit_sha"].as_str().filter(|s| commit(s))?;
        Some(Self {
            repository_id: repository["id"].as_i64()?,
            number: event["number"].as_i64().or_else(|| pr["number"].as_i64())?,
            installation: event["installation"]["id"].as_i64()?.to_string(),
            branch: branch.to_string(),
            merge_commit: merge_commit.to_ascii_lowercase(),
        })
    }
}

/// Queue the promotion when the pull request's scope holds passes; whether it was queued. One query.
///
/// # Errors
/// On a database or queue error.
pub async fn queue(promotion: Option<PromoteCigenPasses>) -> laravel::Result<bool> {
    let Some(promotion) = promotion else { return Ok(false) };
    if !store::has_passes(promotion.repository_id, &store::pull_request_scope(promotion.number)).await? {
        return Ok(false);
    }
    promotion.dispatch().await?;
    Ok(true)
}

#[job(name = "cigen.promote", tries = 3, backoff = [1.minutes(), 10.minutes()])]
impl PromoteCigenPasses {
    async fn handle(self, app: Section<GithubApp>, settings: Section<Settings>) -> laravel::Result<()> {
        super::calls::in_job("cigen.promote", promote(&app, &settings, &self)).await?;
        Ok(())
    }
}

/// Compare the trees of the pull request's newest tested commits with the merge commit's, and copy the passes of those
/// that match into trusted; how many were copied. Every tree is read before anything is copied, so a GitHub error
/// copies nothing (the job tries again).
///
/// # Errors
/// On a database error, or when GitHub fails.
pub async fn promote(app: &GithubApp, settings: &Settings, promotion: &PromoteCigenPasses) -> laravel::Result<u64> {
    let (repository_id, merge_commit) = (promotion.repository_id, &promotion.merge_commit);
    let scope = store::pull_request_scope(promotion.number);
    let tested = store::tested_shas(repository_id, &scope, TESTED_COMMITS).await?;
    if tested.is_empty() {
        return Ok(0);
    }
    let token = github_app::installation_token(app, &promotion.installation).await?;
    let Some(merged) = tree(&token, repository_id, merge_commit).await? else {
        tracing::info!(repository_id, merge_commit, "cigen promotion: GitHub doesn't show the merge commit");
        return Ok(0);
    };
    let mut same = Vec::new();
    for sha in tested {
        if tree(&token, repository_id, &sha).await?.as_ref() == Some(&merged) {
            same.push(sha);
        }
    }
    let git_ref = format!("refs/heads/{}", promotion.branch);
    let copied = store::promote(settings, repository_id, &scope, &same, merge_commit, &git_ref).await?;
    tracing::info!(repository_id, scope, merge_commit, matched = same.len(), copied, "cigen promotion");
    Ok(copied)
}

/// The tree of commit `sha` (`None` when GitHub doesn't show it, or `sha` isn't a commit hash).
async fn tree(token: &str, repository_id: i64, sha: &str) -> laravel::Result<Option<String>> {
    if !commit(sha) {
        return Ok(None);
    }
    let found = github_app::get(token, &format!("/repositories/{repository_id}/git/commits/{sha}")).await?;
    Ok(found.and_then(|c| c["tree"]["sha"].as_str().map(str::to_string)))
}

/// Whether `sha` is a commit hash: 40 hex digits (SHA-1), or 64 (SHA-256).
fn commit(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}
