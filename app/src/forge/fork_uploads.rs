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
//! GitHub gives a fork's run no OIDC token or other secret, and anyone who sees a run in progress can make the same
//! claims. So the run proves a claim is its own: the first request gets a random challenge, the run uploads an
//! artifact named by the challenge's hash ([`proof_artifact`]), and the second request, with the challenge, gets the
//! build once GitHub lists that artifact on the run. The first proven claim of a run attempt and suite wins; any
//! other is refused, and the build is left as it is. A fork build is never approved by itself, unchanged or not. The build is a pull request build only, which a
//! maintainer reviews: it can't approve or change baselines, publish to the gallery or change settings, it says it came
//! from a fork, and it spends only the open source pool. Its token ([`upload_token`]) works on that build's own routes
//! while it's receiving, and nowhere else.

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
    /// First claims (before any proof) checked with GitHub for one repository in an hour, counted before GitHub is
    /// asked: each check costs the repository's installation three API calls.
    #[env("VISUALCI_FORK_BUILD_CHECKS_PER_REPOSITORY", default = 200)]
    pub checks_per_repository: u32,
    /// First claims checked with GitHub for one installation of the App in an hour, all its repositories together:
    /// this caps them well under the installation's 5,000 API calls an hour, which its checks and comments share.
    #[env("VISUALCI_FORK_BUILD_CHECKS_PER_INSTALLATION", default = 1000)]
    pub checks_per_installation: u32,
    /// Fork pull request builds made for one pull request in an hour (every shard's request counts).
    #[env("VISUALCI_FORK_BUILDS_PER_PULL_REQUEST", default = 60)]
    pub per_pull_request: u32,
    /// Fork pull request builds made for one pull request in 30 days.
    #[env("VISUALCI_FORK_BUILDS_PER_PULL_REQUEST_MONTH", default = 300)]
    pub per_pull_request_month: u32,
    /// Claims GitHub refused from one address (an IPv6 address's /48) in an hour, before its claims stop being checked.
    #[env("VISUALCI_FORK_BUILD_REFUSALS_PER_ADDRESS", default = 20)]
    pub refusals_per_address: u32,
    /// Fork pull request builds one organization's projects make in 30 days. One fork (a head repository) makes at
    /// most a fifth of them.
    #[env("VISUALCI_FORK_BUILDS_PER_ORGANIZATION_MONTH", default = 1000)]
    pub per_organization_month: u32,
    /// Fork pull request builds one pull request author's pull requests make in an organization's projects in 30 days.
    #[env("VISUALCI_FORK_BUILDS_PER_AUTHOR_MONTH", default = 100)]
    pub per_author_month: u32,
    /// The most snapshots one fork pull request build takes.
    #[env("VISUALCI_FORK_BUILD_SNAPSHOTS", default = 2000)]
    pub snapshots_per_build: u32,
}

/// Where a request comes from, as the limits count it: an IPv4 address, or an IPv6 address's /48 (a site's usual
/// share, so one network can't spread its requests over the /64s it holds).
#[must_use]
pub fn address_key(ip: std::net::IpAddr) -> String {
    match ip {
        std::net::IpAddr::V4(v4) => v4.to_string(),
        std::net::IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}::/48", s[0], s[1], s[2])
        }
    }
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
    /// The challenge the first request was given, once the run has uploaded its artifact ([`proof_artifact`]).
    #[serde(default)]
    pub proof: Option<String>,
}

/// What GitHub confirmed.
#[derive(Debug)]
pub struct Verified {
    pub project: Project,
    /// `owner:branch`, as the CLI names a fork's branch.
    pub branch: String,
    pub base_branch: String,
    /// The run's page on GitHub.
    pub run_url: String,
    /// Which attempt of the run it is (a re-run keeps the run's id).
    pub run_attempt: u64,
    /// The pull request's head repository (the fork) and its author, by GitHub's ids, which a rename keeps; with the
    /// names they had, for people to read.
    pub head_repository_id: String,
    pub author_id: String,
    pub head_repository: String,
    pub author: String,
    /// The run uploaded the artifact the claim's `proof` names: proof the request comes from the run itself.
    pub proven: bool,
}

/// A new challenge for a claim: random, and only the claimer sees it.
#[must_use]
pub fn challenge() -> String {
    laravel::str::random(40)
}

/// The artifact a run uploads to prove a claim with `challenge` is its own. Artifact names are public, so it's named
/// by the challenge's hash: whoever reads the name can't present the challenge.
#[must_use]
pub fn proof_artifact(challenge: &str) -> String {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(format!("visualci fork proof {challenge}").as_bytes());
    let hex: String = hash.iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("visualci-proof-{hex}")
}

/// Why a claim was refused: the message the CLI prints.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused(pub String);

fn refused<T>(message: impl Into<String>) -> Result<T, Refused> {
    Err(Refused(message.into()))
}

/// A GitHub repository's `owner/name`: letters, digits, `-`, `_` and `.`.
fn valid_repository(repo: &str) -> bool {
    let valid = |p: &str| {
        !p.is_empty() && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    repo.split_once('/').is_some_and(|(owner, name)| valid(owner) && valid(name))
}

/// What a claim can be checked for without asking GitHub: its form, the project linked to the repository, and the
/// installation GitHub would be asked through ([`confirm`] asks it).
///
/// # Errors
/// On a database error (a refusal is `Ok(Err(..))`).
pub async fn prepare(claim: &Claim) -> laravel::Result<Result<Prepared, Refused>> {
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
    let Some(installation) =
        project.forge_installation.clone().filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))
    else {
        return Ok(refused("VisualCI's GitHub App isn't installed on the repository"));
    };
    let Some(repo_api) =
        github_app::linked_repo_api(project.repository_id.as_deref(), project.repository_url.as_deref())
    else {
        return Ok(refused("the project isn't linked to a GitHub repository"));
    };
    Ok(Ok(Prepared { project, installation, repo_api }))
}

/// What VisualCI knows about a claim before asking GitHub: the project, and the App installation GitHub is asked
/// through, which the handler's limits count first.
#[derive(Debug)]
pub struct Prepared {
    pub project: Project,
    pub installation: String,
    repo_api: String,
}

/// A GitHub answer about a claim's repository or pull request, remembered for 30 seconds: a run's retries and its
/// other suites ask the same questions, and each costs the installation an API call.
async fn remembered(token: &str, path: &str) -> laravel::Result<Option<Value>> {
    use laravel::time::ToSpan;
    let key = format!("fork-github:{path}");
    if let Some(text) = laravel::cache::get::<String>(&key).await? {
        return Ok(serde_json::from_str(&text).unwrap_or(None));
    }
    let answer = github_app::get(token, path).await?;
    laravel::cache::put(&key, serde_json::to_string(&answer).unwrap_or_default(), 30.seconds()).await?;
    Ok(answer)
}

/// Check a claim with GitHub, once [`prepare`] found its project: GitHub's word on the claim, and the run's proof.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn confirm(app: &GithubApp, claim: &Claim, prepared: Prepared) -> laravel::Result<Result<Verified, Refused>> {
    use laravel::time::ToSpan;
    let Prepared { project, installation, repo_api } = prepared;
    // A run GitHub said it doesn't have, asked about again within minutes: no calls
    let missing = format!("fork-no-run:{repo_api}:{}", claim.run_id);
    if laravel::cache::get::<i64>(&missing).await?.is_some() {
        return Ok(refused(format!("GitHub has no run {} on the repository", claim.run_id)));
    }
    let token = github_app::installation_token(app, &installation).await?;
    let Some(repo) = remembered(&token, &repo_api).await? else {
        return Ok(refused("GitHub doesn't show the repository to VisualCI's App"));
    };
    let pr = remembered(&token, &format!("{repo_api}/pulls/{}", claim.pr_number)).await?.unwrap_or(Value::Null);
    // The run, fresh: a re-run keeps its id, and only GitHub's answer now names its attempt
    let Some(run) = github_app::get(&token, &format!("{repo_api}/actions/runs/{}", claim.run_id)).await? else {
        laravel::cache::put(&missing, 1, 5.minutes()).await?;
        return Ok(refused(format!("GitHub has no run {} on the repository", claim.run_id)));
    };
    let run_url =
        run["html_url"].as_str().filter(|u| u.starts_with("https://github.com/")).unwrap_or_default().to_string();
    let run_attempt = run["run_attempt"].as_u64().unwrap_or(1);
    let (branch, base_branch) = match check(&repo, &pr, &run, claim) {
        Ok(found) => found,
        Err(refused) => return Ok(Err(refused)),
    };
    // Only the run can upload an artifact to itself
    let proven = match claim.proof.as_deref() {
        Some(challenge) => {
            let name = proof_artifact(challenge);
            let path = format!("{repo_api}/actions/runs/{}/artifacts?name={name}", claim.run_id);
            let listed = github_app::get(&token, &path).await?.unwrap_or(Value::Null);
            listed["artifacts"].as_array().is_some_and(|a| {
                a.iter().any(|x| x["name"].as_str() == Some(name.as_str()) && x["expired"].as_bool() != Some(true))
            })
        }
        None => false,
    };
    let id_of = |v: &Value| v.as_u64().map(|id| id.to_string()).unwrap_or_default();
    let (head_repository_id, author_id) = (id_of(&pr["head"]["repo"]["id"]), id_of(&pr["user"]["id"]));
    let head_repository = pr["head"]["repo"]["full_name"].as_str().unwrap_or_default().to_lowercase();
    let author = pr["user"]["login"].as_str().unwrap_or_default().to_lowercase();
    Ok(Ok(Verified {
        project,
        branch,
        base_branch,
        run_url,
        run_attempt,
        head_repository_id,
        author_id,
        head_repository,
        author,
        proven,
    }))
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

/// Whether a fork build's token may make this request: reading the build at any time, anything else only while it's
/// receiving. (Its snapshots are capped where they're registered, `domain::snapshots::register_all`.)
pub fn may_use(build: &crate::models::Build, method: &axum::http::Method) -> Result<(), String> {
    if method == axum::http::Method::GET || build.state == "receiving" {
        return Ok(());
    }
    Err(format!("build #{} is {}: its upload token only reads it now", build.number, build.state))
}

/// Reserve a place for each snapshot of a fork pull request build's batch, before any is written: in the cache store
/// every web process shares, all at once, so batches sent together can't pass the cap between them. The same batch
/// sent again (a retry) is counted once, and a batch refused gives its places back. Other builds take any number.
/// Near the cap, a copy sent at the same moment as the first may be refused: the client sends it again.
///
/// # Errors
/// When the cache store can't be reached.
pub async fn reserve_snapshots(
    build: &crate::models::Build,
    params: &[crate::domain::snapshots::SnapshotParams],
) -> laravel::Result<Result<(), String>> {
    use laravel::time::ToSpan;
    use sha2::Digest;
    if !build.from_fork {
        return Ok(Ok(()));
    }
    let cap = i64::from(laravel::config().section::<Limits>().snapshots_per_build);
    let batch = i64::try_from(params.len()).unwrap_or(i64::MAX);
    let mut hash = sha2::Sha256::new();
    for p in params {
        hash.update(format!("{}\0{}\0{:?}\n", p.name, p.platform, p.sha256).as_bytes());
    }
    let hex: String = hash.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect();
    let (key, sent) = (format!("fork-snapshots:{}", build.id), format!("fork-batch:{}:{hex}", build.id));
    // A batch already counted (a retry) passes as it is
    if laravel::cache::get::<i64>(&sent).await?.is_some() {
        return Ok(Ok(()));
    }
    // Counted first, then marked as sent: two copies at once can't both pass uncounted, and a copy already counted
    // gives its places back
    if laravel::cache::increment_or_add(&key, batch, 7.hours()).await? > cap {
        laravel::cache::increment_or_add(&key, -batch, 7.hours()).await?;
        return Ok(Err(format!("a fork pull request's build takes at most {cap} snapshots")));
    }
    if !laravel::cache::add(&sent, 1, 7.hours()).await? {
        laravel::cache::increment_or_add(&key, -batch, 7.hours()).await?;
    }
    Ok(Ok(()))
}

/// The key fork upload tokens are signed with: derived from the app key, never the app key itself.
fn token_key() -> laravel::Result<Vec<u8>> {
    use hmac::{Hmac, Mac};
    let app_key = laravel::config().app.key.clone().ok_or_else(|| laravel::Error::msg("APP_KEY isn't set"))?;
    let mut mac =
        Hmac::<sha2::Sha256>::new_from_slice(app_key.as_bytes()).map_err(|e| laravel::Error::msg(e.to_string()))?;
    mac.update(b"visualci fork pull request upload token v1");
    Ok(mac.finalize().into_bytes().to_vec())
}

fn signature(key: &[u8], payload: &str) -> laravel::Result<hmac::Hmac<sha2::Sha256>> {
    use hmac::Mac;
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).map_err(|e| laravel::Error::msg(e.to_string()))?;
    mac.update(payload.as_bytes());
    Ok(mac)
}

/// A token for one fork build's uploads, for [`TOKEN_HOURS`]: `vcf_<build>.<until>.<signature>`.
///
/// # Errors
/// When the app has no key.
pub fn upload_token(build_id: i64) -> laravel::Result<String> {
    use base64::Engine;
    use hmac::Mac;
    let until = laravel::now().timestamp().as_second() + TOKEN_HOURS * 3600;
    let payload = format!("{build_id}.{until}");
    let tag = signature(&token_key()?, &payload)?.finalize().into_bytes();
    Ok(format!("{TOKEN_PREFIX}{payload}.{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(tag)))
}

/// The build a fork upload token is for, while it works.
#[must_use]
pub fn token_build(token: &str) -> Option<i64> {
    use base64::Engine;
    use hmac::Mac;
    let (payload, tag) = token.strip_prefix(TOKEN_PREFIX)?.rsplit_once('.')?;
    let tag = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(tag).ok()?;
    signature(&token_key().ok()?, payload).ok()?.verify_slice(&tag).ok()?;
    let (build, until) = payload.split_once('.')?;
    let until: i64 = until.parse().ok()?;
    (laravel::now().timestamp().as_second() < until).then(|| build.parse().ok()).flatten()
}

#[cfg(test)]
#[path = "fork_uploads_tests.rs"]
mod tests;
