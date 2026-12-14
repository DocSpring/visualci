//! Builds from a GitHub Actions run with no VisualCI token (sc-12401): the run's OIDC ID token says which repository,
//! run, event, branch and commit it is, signed by GitHub, so a workflow needs `permissions: id-token: write` and no
//! secret. The CLI asks the runner for an ID token whose audience is the API's URL ([`Settings::audience`]) and sends
//! it to `POST /api/v1/builds/oidc` (`http::api::oidc_builds`), which makes (or joins) the run's build and answers
//! with a token for that build's uploads alone (`forge::upload_tokens`, `vco_`).
//!
//! What is checked, and why:
//!
//! - The signature: RS256 only (the header's `alg` must be exactly `RS256`; `none`, HMAC and every other algorithm are
//!   refused before any key is looked at), with the key GitHub's JWKS names by the header's `kid`. The JWKS is cached
//!   for an hour; an unknown `kid` fetches it again at most once a minute, so made-up `kid`s can't make VisualCI call
//!   GitHub more often.
//! - `iss` is exactly <https://token.actions.githubusercontent.com>: tokens from anywhere else, GitHub Enterprise
//!   Server included, are refused.
//! - `aud` is this server's audience, so a token minted for another service (or another VisualCI install) can't be
//!   replayed here.
//! - `exp`, `nbf` and `iat`, with a minute's leeway, and the token is at most [`MAX_AGE_SECONDS`] old whatever its
//!   `exp`: the CLI exchanges it the moment it gets it, so a token copied from a log is soon useless.
//! - `repository_id` (GitHub's numeric id, which renames and transfers keep) matches a live project's linked
//!   repository id. Never the name: a repository deleted and made again under the same name has another id. Then, on
//!   every event, GitHub is asked through the project's App installation for that repository by its id: the
//!   installation must see it and its owner must be `repository_owner_id`, or the token is refused. A repository
//!   transferred to another owner keeps its id, and a link made by name can outlive the owner's login.
//! - `event_name` is one of [`EVENTS`]: push, pull_request, merge_group, workflow_dispatch and schedule, which only
//!   people who can write to the repository (or GitHub itself) start. Every other event is refused: issue_comment,
//!   issues, discussion, watch and the rest run on the default branch for anyone who can comment or star, and a fresh
//!   suite's first build there would become its baseline. `pull_request_target` and `workflow_run` run in the base
//!   repository with its secrets for events a fork can cause; a project token there is a choice the workflow's author
//!   makes with `secrets.VISUALCI_TOKEN`, never something `id-token: write` gives by itself.
//! - The build describes the run the token is for: on `pull_request`, the pull request number in `ref`
//!   (`refs/pull/<n>/merge`), `head_ref` as the branch and `base_ref` as the base branch, and the commit is the pull
//!   request's head as of the run: the second parent of the merge commit the run was made for (`sha`), which GitHub is
//!   asked about through the App. GitHub is also asked whether the pull request comes from the repository itself: a
//!   fork's pull request never gets a build this way (a private repository can give a fork's runs ID tokens, and its
//!   branch names aren't the repository's). On every other event, `ref` is a branch (`refs/heads/<branch>`) that is the
//!   build's branch, `sha` is the build's commit, and the build has no pull request. A merge_group run's branch must
//!   be the merge queue's (`gh-readonly-queue/<base>/pr-<n>-<sha>`, which only GitHub writes), and no other event's
//!   may be.
//!
//! The build is the project's own CI build, billed to its organization as a token's would be. A run's jobs that use
//! the same suite name join one build (the nonce is `<run_id>-<run_attempt>-<name>`, the action's own), and a run
//! attempt makes at most [`Settings::builds_per_run`] builds, so a leaked ID token can't make more. Exchanges are
//! counted per repository an hour.

use laravel::db;
use serde_json::Value;

use super::github_app;
use crate::config::GithubApp;
use crate::models::Project;

/// GitHub Actions' OIDC issuer: the only `iss` taken.
pub const ISSUER: &str = "https://token.actions.githubusercontent.com";

/// The audience the CLI asks for when it talks to VisualCI's hosted API: its URL.
pub const DEFAULT_AUDIENCE: &str = "https://api.visualci.com";

/// How far a token's times may be off: GitHub's clocks and ours.
/// The events whose runs get a build for their ID token: those only writers (or GitHub) start (see the module docs).
pub const EVENTS: [&str; 5] = ["push", "pull_request", "merge_group", "workflow_dispatch", "schedule"];

pub const LEEWAY_SECONDS: i64 = 60;

/// The oldest ID token taken, by its `iat`, whatever its `exp` says.
pub const MAX_AGE_SECONDS: i64 = 15 * 60;

/// The longest ID token read: GitHub's are about 1 KB.
const MAX_TOKEN_BYTES: usize = 16 * 1024;

/// Builds from GitHub Actions' OIDC ID tokens (`POST /api/v1/builds/oidc`).
#[derive(Clone, envschema::Settings)]
#[settings(title = "GitHub Actions builds without a token (OIDC)")]
pub struct Settings {
    /// The audience an ID token must name: the API's URL, which the CLI asks GitHub for. A self-hosted install sets
    /// it to its own API URL (the `VISUALCI_API_URL` its CLIs use, with no trailing slash).
    #[env("VISUALCI_GITHUB_OIDC_AUDIENCE", default = "https://api.visualci.com")]
    pub audience: String,
    /// Where GitHub publishes the keys its ID tokens are signed with.
    #[env("VISUALCI_GITHUB_OIDC_JWKS_URL", default = "https://token.actions.githubusercontent.com/.well-known/jwks")]
    pub jwks_url: String,
    /// ID tokens exchanged for one repository in an hour (every job of every run counts).
    #[env("VISUALCI_GITHUB_OIDC_EXCHANGES_PER_REPOSITORY", default = 2000)]
    pub exchanges_per_repository: u32,
    /// Builds one run attempt makes (one per suite name; the run's jobs with the same name share one).
    #[env("VISUALCI_GITHUB_OIDC_BUILDS_PER_RUN", default = 20)]
    pub builds_per_run: u32,
}

/// Why a token or its build was refused: the message the CLI prints.
pub use super::fork_uploads::Refused;
use super::fork_uploads::{pick_linked, refused};

/// What a verified ID token says about its run.
#[derive(Debug, Clone)]
pub struct Claims {
    /// `owner/name`, for messages only: matching is by [`Claims::repository_id`].
    pub repository: String,
    pub repository_id: String,
    pub repository_owner_id: String,
    pub run_id: String,
    pub run_attempt: String,
    pub event_name: String,
    /// `refs/heads/main`, `refs/pull/7/merge`.
    pub git_ref: String,
    pub sha: String,
    /// On pull requests: the head and base branches.
    pub head_ref: Option<String>,
    pub base_ref: Option<String>,
}

fn b64(part: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(part).ok()
}

/// A GitHub id claim: digits, sent as a string (or, should GitHub change it, a number).
fn id_claim(v: &Value) -> Option<String> {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_u64()?.to_string(),
        _ => return None,
    };
    (!text.is_empty() && text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit())).then_some(text)
}

fn text_claim(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty() && s.len() <= 1024).map(str::to_string)
}

/// A time claim: whole seconds since the epoch.
fn time_claim(v: &Value) -> Option<i64> {
    v.as_i64()
}

/// The ID token's header, checked before any key is looked at: RS256 and a key id.
fn header_kid(header: &str) -> Result<String, Refused> {
    let header: Value = b64(header)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(|| Refused("the ID token isn't a JWT".into()))?;
    if header["alg"].as_str() != Some("RS256") {
        return refused(format!(
            "the ID token is signed with {}, not RS256: only GitHub Actions' own ID tokens are taken",
            header["alg"].as_str().unwrap_or("nothing")
        ));
    }
    if header.get("typ").is_some_and(|t| t.as_str() != Some("JWT")) {
        return refused("the ID token's type isn't JWT");
    }
    header["kid"]
        .as_str()
        .filter(|k| !k.is_empty() && k.len() <= 200)
        .map(str::to_string)
        .ok_or_else(|| Refused("the ID token names no signing key".into()))
}

/// The RSA keys (`n`, `e`) of a JWKS, by key id: RS256 signing keys only, the first 20.
fn keys_of(jwks: &Value) -> serde_json::Map<String, Value> {
    let mut keys = serde_json::Map::new();
    for key in jwks["keys"].as_array().into_iter().flatten().take(20) {
        let rsa = key["kty"] == "RSA"
            && key.get("alg").is_none_or(|a| a == "RS256")
            && key.get("use").is_none_or(|u| u == "sig");
        if let (true, Some(kid), Some(n), Some(e)) = (rsa, key["kid"].as_str(), key["n"].as_str(), key["e"].as_str()) {
            keys.insert(kid.to_string(), serde_json::json!({ "n": n, "e": e }));
        }
    }
    keys
}

const JWKS_KEY: &str = "github-oidc:jwks";
const JWKS_FETCHED_KEY: &str = "github-oidc:jwks-fetched";

/// Fetch GitHub's JWKS, at most once a minute (across web processes, through the cache store), and keep its keys for
/// an hour. `None` when it was fetched less than a minute ago.
async fn fetch_keys(settings: &Settings) -> laravel::Result<Option<serde_json::Map<String, Value>>> {
    use laravel::time::ToSpan;
    if !laravel::cache::add(JWKS_FETCHED_KEY, 1, 1.minutes()).await? {
        return Ok(None);
    }
    let response = laravel::http::client::get(&settings.jwks_url)
        .header("accept", "application/json")
        .header("user-agent", "visualci")
        .total_timeout(10.seconds())
        .await
        .map_err(|e| laravel::Error::msg(format!("GitHub's OIDC keys: {e}")))?;
    if !response.successful() || response.bytes().len() > 64 * 1024 {
        return Err(laravel::Error::msg(format!(
            "GitHub's OIDC keys: HTTP {}, {} bytes",
            response.status(),
            response.bytes().len()
        )));
    }
    let jwks: Value = response.json().map_err(|e| laravel::Error::msg(format!("GitHub's OIDC keys: {e}")))?;
    let keys = keys_of(&jwks);
    laravel::cache::put(JWKS_KEY, Value::Object(keys.clone()).to_string(), 1.hours()).await?;
    Ok(Some(keys))
}

/// The signing key GitHub names `kid`: from the cached JWKS, else fetched again (at most once a minute).
async fn key(settings: &Settings, kid: &str) -> laravel::Result<Option<(String, String)>> {
    let of = |keys: &serde_json::Map<String, Value>| {
        keys.get(kid).and_then(|k| Some((k["n"].as_str()?.to_string(), k["e"].as_str()?.to_string())))
    };
    let cached = laravel::cache::get::<String>(JWKS_KEY).await?;
    if let Some(text) = &cached {
        let keys: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        if let Some(found) = keys.as_object().and_then(of) {
            return Ok(Some(found));
        }
    }
    match fetch_keys(settings).await? {
        Some(keys) => Ok(of(&keys)),
        // Fetched less than a minute ago: an unknown key id stays unknown, but no keys at all is the fetch failing
        None if cached.is_some() => Ok(None),
        None => Err(laravel::Error::msg("GitHub's OIDC keys couldn't be fetched in the last minute")),
    }
}

/// Verify an ID token: its signature with GitHub's key, its issuer, `audience` (builds' is [`Settings::audience`];
/// cigen's pass-record store takes `cigen`) and times, and the claims VisualCI reads. A refusal says what was wrong.
///
/// # Errors
/// When GitHub's keys can't be fetched.
pub async fn verify(settings: &Settings, token: &str, audience: &str) -> laravel::Result<Result<Claims, Refused>> {
    if token.len() > MAX_TOKEN_BYTES {
        return Ok(refused("the ID token is too long"));
    }
    let parts: Vec<&str> = token.split('.').collect();
    let [header, payload, signature] = parts[..] else {
        return Ok(refused("the ID token isn't a JWT"));
    };
    let kid = match header_kid(header) {
        Ok(kid) => kid,
        Err(e) => return Ok(Err(e)),
    };
    let Some((n, e)) = key(settings, &kid).await? else {
        return Ok(refused(format!("GitHub doesn't list the key the ID token is signed with ({kid})")));
    };
    let valid = jsonwebtoken::DecodingKey::from_rsa_components(&n, &e)
        .and_then(|key| {
            jsonwebtoken::crypto::verify(
                signature,
                format!("{header}.{payload}").as_bytes(),
                &key,
                jsonwebtoken::Algorithm::RS256,
            )
        })
        .unwrap_or(false);
    if !valid {
        return Ok(refused("the ID token's signature isn't GitHub's"));
    }
    let Some(claims) = b64(payload).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object)
    else {
        return Ok(refused("the ID token's claims aren't JSON"));
    };
    Ok(check_claims(audience, &claims, laravel::now().timestamp().as_second()))
}

/// The claims of a token whose signature is GitHub's: issuer, audience, times, and the run's details.
fn check_claims(audience: &str, claims: &Value, now: i64) -> Result<Claims, Refused> {
    if claims["iss"].as_str() != Some(ISSUER) {
        return refused(format!("the ID token's issuer isn't {ISSUER}"));
    }
    let audience = audience.trim_end_matches('/');
    let aud_ok = match &claims["aud"] {
        Value::String(a) => a.trim_end_matches('/') == audience,
        Value::Array(list) => list.iter().any(|a| a.as_str().is_some_and(|a| a.trim_end_matches('/') == audience)),
        _ => false,
    };
    if !aud_ok {
        // The CLI asks for its API URL; cigen asks for `cigen`
        let hint = if audience.contains("://") { ": the CLI asks for its API URL as the audience" } else { "" };
        return refused(format!("the ID token's audience is {}, not {audience}{hint}", claims["aud"]));
    }
    let (Some(exp), Some(iat)) = (time_claim(&claims["exp"]), time_claim(&claims["iat"])) else {
        return refused("the ID token has no expiry or issue time");
    };
    if now >= exp + LEEWAY_SECONDS {
        return refused("the ID token has expired: ask GitHub for a new one");
    }
    if iat > now + LEEWAY_SECONDS
        || claims.get("nbf").is_some_and(|nbf| time_claim(nbf).is_none_or(|nbf| nbf > now + LEEWAY_SECONDS))
    {
        return refused("the ID token isn't valid yet");
    }
    if now - iat > MAX_AGE_SECONDS {
        return refused("the ID token is too old: the CLI exchanges a new one at once");
    }
    let id = |name: &str| id_claim(&claims[name]);
    let text = |name: &str| text_claim(&claims[name]);
    let missing = || {
        Refused("the ID token lacks GitHub Actions' run claims (repository_id, run_id, event_name, ref, sha)".into())
    };
    let repository_id = id("repository_id").ok_or_else(missing)?;
    let repository_owner_id = id("repository_owner_id").ok_or_else(missing)?;
    let run_id = id("run_id").ok_or_else(missing)?;
    let run_attempt = id("run_attempt").ok_or_else(missing)?;
    let repository = text("repository").ok_or_else(missing)?;
    let event_name = text("event_name").ok_or_else(missing)?;
    let git_ref = text("ref").ok_or_else(missing)?;
    let sha = text("sha").ok_or_else(missing)?;
    if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return refused("the ID token's sha isn't a commit");
    }
    Ok(Claims {
        repository,
        repository_id,
        repository_owner_id,
        run_id,
        run_attempt,
        event_name,
        git_ref,
        sha,
        head_ref: text_claim(&claims["head_ref"]),
        base_ref: text_claim(&claims["base_ref"]),
    })
}

/// The live GitHub project linked to the token's repository, by its id: the only one, or the one `named`
/// (`org/project`) among several. Checks the project's App installation sees the repository by its id, and that its
/// owner is the token's `repository_owner_id`.
///
/// # Errors
/// On a database error, or when GitHub can't be reached.
pub async fn project_for(
    app: &GithubApp,
    claims: &Claims,
    named: Option<&str>,
) -> laravel::Result<Result<Project, Refused>> {
    let id = claims.repository_id.clone();
    let rows = db::query!(
        "SELECT id FROM projects WHERE forge = 'github' AND deleted_at IS NULL AND repository_id = {id} \
         ORDER BY id LIMIT 20"
    )
    .select()
    .await?;
    let repository = &claims.repository;
    let hint = format!(
        " (GitHub repository id {}): install VisualCI's GitHub App on it, or pass a project token",
        claims.repository_id
    );
    let project = match pick_linked(&rows, named, repository, &hint).await? {
        Ok(project) => project,
        Err(refused) => return Ok(Err(refused)),
    };
    let Some(installation) =
        project.forge_installation.clone().filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))
    else {
        return Ok(refused(format!("VisualCI's GitHub App isn't installed on {repository}: install it again")));
    };
    let account: Option<String> =
        db::query!("SELECT account_id FROM github_installations WHERE installation_id = {installation}")
            .scalar()
            .await?;
    // Asked of GitHub every time: the installation's row may be missing, and a transferred repository keeps its id
    let seen = remembered(app, &installation, &format!("/repositories/{id}"), 300).await?.unwrap_or(Value::Null);
    let id_of = |v: &Value| v.as_u64().map(|n| n.to_string());
    if id_of(&seen["id"]).as_deref() != Some(id.as_str()) {
        return Ok(refused(format!(
            "VisualCI's GitHub App can't see {repository} (GitHub repository id {id}) for this project: install it on \
             the repository again"
        )));
    }
    let owner = &claims.repository_owner_id;
    if account.is_some_and(|a| a != *owner) || id_of(&seen["owner"]["id"]).as_ref() != Some(owner) {
        return Ok(refused(format!(
            "{repository}'s owner isn't the account VisualCI's GitHub App is installed on for this project"
        )));
    }
    Ok(Ok(project))
}

/// The commit, branch, pull request and base branch the build must have, from the token's claims (and for a pull
/// request, GitHub's answers about it).
#[derive(Debug, PartialEq, Eq)]
pub struct Bound {
    pub commit: String,
    pub branch: String,
    pub pr_number: Option<i32>,
    pub base_branch: Option<String>,
}

/// A GitHub answer through the project's installation, remembered for `seconds`: a run's jobs ask the same questions.
async fn remembered(app: &GithubApp, installation: &str, path: &str, seconds: i64) -> laravel::Result<Option<Value>> {
    use laravel::time::ToSpan;
    let key = format!("oidc-github:{installation}:{path}");
    if let Some(text) = laravel::cache::get::<String>(&key).await? {
        return Ok(serde_json::from_str(&text).unwrap_or(None));
    }
    let token = github_app::installation_token(app, installation).await?;
    let answer = github_app::get(&token, path).await?;
    laravel::cache::put(&key, serde_json::to_string(&answer).unwrap_or_default(), seconds.seconds()).await?;
    Ok(answer)
}

/// What the build may be, given the token's claims and what the request sent: the event's rules (see the module's
/// docs). The request's commit, branch, pull request and base branch must be the run's.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn bind(
    app: &GithubApp,
    project: &Project,
    claims: &Claims,
    sent: &crate::domain::builds::CreateParams,
) -> laravel::Result<Result<Bound, Refused>> {
    let event = claims.event_name.as_str();
    if matches!(event, "pull_request_target" | "workflow_run") {
        return Ok(refused(format!(
            "a {event} run doesn't get a build for its ID token: it runs with the repository's secrets for events a \
             fork can cause. Pass a project token (secrets.VISUALCI_TOKEN) there"
        )));
    }
    if !EVENTS.contains(&event) {
        return Ok(refused(format!(
            "a {event} run doesn't get a build for its ID token: only {} runs do, since people outside the \
             repository can start others. Pass a project token (secrets.VISUALCI_TOKEN) there",
            EVENTS.join(", ")
        )));
    }
    let commit = sent.commit.to_ascii_lowercase();
    if event != "pull_request" {
        let Some(branch) = claims.git_ref.strip_prefix("refs/heads/") else {
            return Ok(refused(format!("the run is for {}, not a branch", claims.git_ref)));
        };
        // A merge queue's run is for the queue's own branch, which only GitHub writes to; and only its runs are
        let queue = crate::domain::merge_queue::queued_pr(branch).is_some();
        if queue != (event == "merge_group") {
            return Ok(refused(if queue {
                format!("a {event} run can't be for the merge queue's branch {branch}")
            } else {
                format!("a merge_group run is for a merge queue's branch, not {branch}")
            }));
        }
        if !commit.eq_ignore_ascii_case(&claims.sha) || sent.branch != branch || sent.pr_number.is_some() {
            return Ok(refused(format!(
                "the build must be the run's own: commit {} on branch {branch} with no pull request (it sent {} on \
                 {}{})",
                claims.sha,
                sent.commit,
                sent.branch,
                sent.pr_number.map(|n| format!(", pull request #{n}")).unwrap_or_default()
            )));
        }
        return Ok(Ok(Bound { commit, branch: branch.to_string(), pr_number: None, base_branch: None }));
    }
    let number = claims
        .git_ref
        .strip_prefix("refs/pull/")
        .and_then(|r| r.strip_suffix("/merge"))
        .and_then(|n| n.parse::<i32>().ok())
        .filter(|n| *n > 0);
    let (Some(number), Some(head), Some(base)) = (number, claims.head_ref.clone(), claims.base_ref.clone()) else {
        return Ok(refused(format!("the pull request run's ref is {}, not refs/pull/<number>/merge", claims.git_ref)));
    };
    if sent.pr_number != Some(number) || sent.branch != head || sent.base_branch.as_ref().is_some_and(|b| *b != base) {
        return Ok(refused(format!(
            "the build must be pull request #{number}'s, on branch {head} into {base} (it sent {}{})",
            sent.branch,
            sent.pr_number.map(|n| format!(", pull request #{n}")).unwrap_or_default()
        )));
    }
    let installation = project.forge_installation.clone().unwrap_or_default();
    let repo_api = format!("/repositories/{}", claims.repository_id);
    let pr = remembered(app, &installation, &format!("{repo_api}/pulls/{number}"), 30).await?.unwrap_or(Value::Null);
    let id_of = |v: &Value| v.as_u64().map(|id| id.to_string());
    if id_of(&pr["base"]["repo"]["id"]).as_deref() != Some(claims.repository_id.as_str()) {
        return Ok(refused(format!(
            "GitHub doesn't show pull request #{number} on {} to VisualCI's App",
            claims.repository
        )));
    }
    if id_of(&pr["head"]["repo"]["id"]).as_deref() != Some(claims.repository_id.as_str()) {
        return Ok(refused(format!(
            "pull request #{number} comes from a fork, which gets no build for an ID token: see the GitHub Actions \
             docs, \"Pull requests from forks\""
        )));
    }
    // The merge commit the run was made for: its second parent is the pull request's head as of the run
    let merge = remembered(app, &installation, &format!("{repo_api}/commits/{}", claims.sha), 3600)
        .await?
        .unwrap_or(Value::Null);
    let head_commit = merge["parents"].get(1).and_then(|p| p["sha"].as_str()).unwrap_or_default();
    if !head_commit.eq_ignore_ascii_case(&commit) {
        return Ok(refused(format!(
            "{} isn't the head commit pull request #{number}'s run was made for{}",
            sent.commit,
            if head_commit.is_empty() { String::new() } else { format!(" ({head_commit})") }
        )));
    }
    Ok(Ok(Bound { commit, branch: head, pr_number: Some(number), base_branch: Some(base) }))
}

#[cfg(test)]
#[path = "github_oidc_tests.rs"]
mod tests;
