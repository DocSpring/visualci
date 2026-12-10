//! Uploads without a token from a fork pull request's GitHub Actions run (sc-12111). GitHub gives a fork's
//! `pull_request` run no secrets, so a new open-source project's setup PR, which usually comes from a fork, would
//! otherwise have no build at all. As Codecov does, VisualCI takes the run's word for it after asking GitHub, through
//! the App's installation on the base repository, that:
//!
//! - the repository is public, linked to a live project that counts as open source (its builds draw on the open-source
//!   pool, so a stranger can never spend an organization's paid credits);
//! - the pull request is open, comes from another repository (a fork), and its head is the commit;
//! - the run belongs to the repository and the commit, ran for `pull_request` from the pull request's head repository,
//!   and hasn't finished.
//!
//! GitHub gives a fork's run no OIDC token either, so the run's own claims are what's checked. Anyone who sees an open
//! fork pull request with a run in progress could send a build for its head commit in the meantime: that build is a
//! pull request build only, which a maintainer reviews, can't approve or change baselines, publish to the gallery or
//! change settings, and says it came from a fork. The request gets a token for that one build
//! ([`upload_token`]), refused on every other route.

use laravel::db;
use serde_json::Value;

use super::github_app;
use crate::config::GithubApp;
use crate::models::Project;

/// Limits on fork pull request builds (`POST /api/v1/builds/fork`), counted an hour at a time in the cache store.
#[derive(Clone, envschema::Settings)]
#[settings(title = "Fork pull request builds")]
pub struct Limits {
    /// Fork pull request builds asked for from one address in an hour, before GitHub is asked about them.
    #[env("VISUALCI_FORK_BUILDS_PER_ADDRESS", default = 60)]
    pub per_address: u32,
    /// Fork pull request builds checked with GitHub for one repository in an hour: each check costs its installation
    /// three API calls, so this caps them well under its 5,000 an hour.
    #[env("VISUALCI_FORK_BUILD_CHECKS_PER_REPOSITORY", default = 200)]
    pub checks_per_repository: u32,
    /// Fork pull request builds made for one pull request in an hour (every shard's request counts).
    #[env("VISUALCI_FORK_BUILDS_PER_PULL_REQUEST", default = 60)]
    pub per_pull_request: u32,
}

/// How long a fork build's upload token works: GitHub's longest job.
pub const TOKEN_HOURS: i64 = 6;

/// The prefix of a fork build's upload token.
pub const TOKEN_PREFIX: &str = "vcf_";

/// What the run says about itself.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    /// The base repository, `owner/name`.
    pub repository: String,
    pub pr_number: i32,
    pub commit: String,
    /// `GITHUB_RUN_ID`.
    #[serde(deserialize_with = "crate::domain::lenient::number")]
    pub run_id: u64,
    /// `org/project`, when more than one project is linked to the repository.
    #[serde(default)]
    pub project: Option<String>,
}

/// What GitHub confirmed.
#[derive(Debug)]
pub struct Verified {
    pub project: Project,
    /// `owner:branch`, as the CLI names a fork's branch.
    pub branch: String,
    pub base_branch: String,
}

/// Why a claim was refused: the message the CLI prints.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused(pub String);

fn refused(message: impl Into<String>) -> Result<Verified, Refused> {
    Err(Refused(message.into()))
}

/// A GitHub repository's `owner/name`: letters, digits, `-`, `_` and `.`.
fn valid_repository(repo: &str) -> bool {
    let valid = |p: &str| {
        !p.is_empty() && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    repo.split_once('/').is_some_and(|(owner, name)| valid(owner) && valid(name))
}

/// Check a claim with GitHub.
///
/// # Errors
/// On a database error, or when GitHub can't be reached (a refusal is `Ok(Err(..))`).
pub async fn verify(app: &GithubApp, claim: &Claim) -> laravel::Result<Result<Verified, Refused>> {
    if !valid_repository(&claim.repository) || claim.pr_number < 1 {
        return Ok(refused("repository must be owner/name, and pr_number a pull request's number"));
    }
    if claim.commit.len() != 40 || !claim.commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(refused("commit must be the pull request's full head commit"));
    }
    let project = match project_for(claim).await? {
        Ok(project) => project,
        Err(e) => return Ok(Err(e)),
    };
    if !crate::domain::credits::counts_as_open_source(&project) {
        return Ok(refused(
            "uploads without a token are for open-source projects: this project needs VISUALCI_TOKEN, which GitHub \
             doesn't give a fork's pull_request run (see the GitHub Actions docs, \"Pull requests from forks\")",
        ));
    }
    let Some(installation) = project.forge_installation.as_deref().filter(|i| i.bytes().all(|b| b.is_ascii_digit()))
    else {
        return Ok(refused("VisualCI's GitHub App isn't installed on the repository"));
    };
    let token = github_app::installation_token(app, installation).await?;
    let Some(repo_api) =
        github_app::linked_repo_api(project.repository_id.as_deref(), project.repository_url.as_deref())
    else {
        return Ok(refused("the project isn't linked to a GitHub repository"));
    };
    let Some(repo) = github_app::repository(&token, &repo_api).await? else {
        return Ok(refused("GitHub doesn't show the repository to VisualCI's App"));
    };
    let pr = github_app::get(&token, &format!("{repo_api}/pulls/{}", claim.pr_number)).await?.unwrap_or(Value::Null);
    let run =
        github_app::get(&token, &format!("{repo_api}/actions/runs/{}", claim.run_id)).await?.unwrap_or(Value::Null);
    Ok(check(&repo, &pr, &run, claim).map(|(branch, base_branch)| Verified { project, branch, base_branch }))
}

/// The claim against GitHub's answers: the pull request's `owner:branch` and base branch, or why it's refused.
fn check(repo: &Value, pr: &Value, run: &Value, claim: &Claim) -> Result<(String, String), Refused> {
    let name = repo["full_name"].as_str().unwrap_or_default();
    if repo["private"].as_bool() != Some(false) || repo["visibility"].as_str().is_some_and(|v| v != "public") {
        return Err(Refused("uploads without a token are for public repositories only".into()));
    }
    if !name.eq_ignore_ascii_case(&claim.repository) {
        return Err(Refused(format!("the project is linked to {name}, not {}", claim.repository)));
    }
    let head_repo = pr["head"]["repo"]["full_name"].as_str().unwrap_or_default();
    if pr["state"] != "open" {
        return Err(Refused(format!("pull request #{} isn't open", claim.pr_number)));
    }
    if head_repo.is_empty() || head_repo.eq_ignore_ascii_case(name) {
        return Err(Refused(format!(
            "pull request #{} isn't from a fork: its own repository's runs have VISUALCI_TOKEN",
            claim.pr_number
        )));
    }
    if !pr["head"]["sha"].as_str().is_some_and(|sha| sha.eq_ignore_ascii_case(&claim.commit)) {
        return Err(Refused(format!(
            "{} isn't pull request #{}'s head commit (pushed again since?)",
            claim.commit, claim.pr_number
        )));
    }
    let run_ok = run["repository"]["full_name"].as_str().is_some_and(|r| r.eq_ignore_ascii_case(name))
        && run["head_sha"].as_str().is_some_and(|sha| sha.eq_ignore_ascii_case(&claim.commit))
        && run["event"] == "pull_request"
        && run["head_repository"]["full_name"].as_str().is_some_and(|r| r.eq_ignore_ascii_case(head_repo));
    if !run_ok {
        return Err(Refused(format!(
            "run {} isn't this repository's pull_request run for {} from {head_repo}",
            claim.run_id, claim.commit
        )));
    }
    if !matches!(run["status"].as_str(), Some("queued" | "in_progress")) {
        return Err(Refused(format!("run {} has finished: uploads come from a run in progress", claim.run_id)));
    }
    let (Some(label), Some(base)) = (pr["head"]["label"].as_str(), pr["base"]["ref"].as_str()) else {
        return Err(Refused(format!("GitHub didn't name pull request #{}'s branches", claim.pr_number)));
    };
    Ok((label.to_string(), base.to_string()))
}

/// The live GitHub project linked to the repository: the only one, or the one the claim names among several.
async fn project_for(claim: &Claim) -> laravel::Result<Result<Project, Refused>> {
    let url = format!("https://github.com/{}", claim.repository.to_lowercase());
    let rows = db::query!(
        "SELECT id FROM projects WHERE forge = 'github' AND deleted_at IS NULL \
           AND lower(rtrim(repository_url, '/')) = {url} ORDER BY id LIMIT 20"
    )
    .select()
    .await?;
    let mut projects = Vec::with_capacity(rows.len());
    for row in &rows {
        if let Some(p) = Project::find_live(row.try_get("id")?).await? {
            projects.push(p);
        }
    }
    let found = match (projects.len(), &claim.project) {
        (0, _) => return Ok(Err(Refused(format!("no VisualCI project is linked to {}", claim.repository)))),
        (1, None) => projects.into_iter().next(),
        (_, None) => {
            return Ok(Err(Refused(format!(
                "several projects are linked to {}: name one (`project: org/project` in visualci.yml)",
                claim.repository
            ))));
        }
        (_, Some(named)) => {
            let mut found = None;
            for p in projects {
                let org = crate::models::Organization::find(p.organization_id).await?;
                if org.is_some_and(|o| format!("{}/{}", o.slug, p.slug).eq_ignore_ascii_case(named)) {
                    found = Some(p);
                }
            }
            found
        }
    };
    Ok(found.ok_or_else(|| Refused(format!("no project of that name is linked to {}", claim.repository))))
}

/// A token for uploads to one fork build, for [`TOKEN_HOURS`]: encrypted, stored nowhere.
///
/// # Errors
/// When encryption fails.
pub fn upload_token(build_id: i64) -> laravel::Result<String> {
    let until = laravel::now().timestamp().as_second() + TOKEN_HOURS * 3600;
    Ok(format!("{TOKEN_PREFIX}{}", laravel::crypt::encrypt_string(&format!("fork-build:{build_id}:{until}"))?))
}

/// The build a fork upload token is for, while it works.
#[must_use]
pub fn token_build(token: &str) -> Option<i64> {
    let plain = laravel::crypt::decrypt_string(token.strip_prefix(TOKEN_PREFIX)?).ok()?;
    let (build, until) = plain.strip_prefix("fork-build:")?.split_once(':')?;
    let until: i64 = until.parse().ok()?;
    (laravel::now().timestamp().as_second() < until).then(|| build.parse().ok()).flatten()
}

#[cfg(test)]
#[path = "fork_uploads_tests.rs"]
mod tests;
