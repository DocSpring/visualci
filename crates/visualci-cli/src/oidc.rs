//! `visualci build create` in a GitHub Actions job with `permissions: id-token: write` and no VisualCI token: the CLI
//! asks the runner for an OIDC ID token whose audience is the API's URL, and VisualCI answers with the run's build
//! (the job's own, or the one the run's other jobs with the same suite name made) and a token for that build alone,
//! written to `--token-file` for the steps that upload and finalize. VisualCI checks the token was signed by GitHub
//! for a repository linked to a project, and that the build is that run's commit and branch.

use std::path::Path;

use anyhow::{Context, Result};
use serde_json::json;

use crate::builds::fork_pr::ForkArgs;
use crate::cli::{BuildOptions, Connection};
use crate::client::{self, Client};

/// The exit status when VisualCI refuses the ID token because no VisualCI project is linked to the run's repository,
/// and a first run can't make one. The GitHub Action skips with a notice in a repository GitHub calls a fork (someone's
/// own fork, with nothing set up), and fails anywhere else.
pub(crate) const NOT_LINKED_EXIT: i32 = 5;

/// How `build create` signs in: a token always wins, then a fork pull request's proof asked for by name, then GitHub's
/// ID token.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SignIn {
    Token,
    Oidc,
    ForkPr,
}

/// Which way `build create` signs in. Without a token, the fork pull request's proof when asked for by name
/// (`--fork-pr`, which the action passes only on a fork's pull request); else an ID token when the job may ask for
/// one; else the token path, which says what's missing.
pub(crate) fn sign_in(has_token: bool, oidc: bool, fork_pr: bool) -> SignIn {
    match (has_token, fork_pr, oidc) {
        (true, _, _) => SignIn::Token,
        (false, true, _) => SignIn::ForkPr,
        (false, false, true) => SignIn::Oidc,
        (false, false, false) => SignIn::Token,
    }
}

/// Whether this job may ask GitHub for an ID token: it runs in GitHub Actions with `permissions: id-token: write`.
pub(crate) fn available(get: &dyn Fn(&str) -> Option<String>) -> bool {
    get("ACTIONS_ID_TOKEN_REQUEST_URL").is_some() && get("ACTIONS_ID_TOKEN_REQUEST_TOKEN").is_some()
}

/// The URL that asks the runner for an ID token with this audience.
pub(crate) fn request_url(base: &str, audience: &str) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(base).context("ACTIONS_ID_TOKEN_REQUEST_URL isn't a URL")?;
    url.query_pairs_mut().append_pair("audience", audience);
    Ok(url)
}

/// An ID token from the runner, for `audience` (the API's URL, which VisualCI checks).
fn id_token(get: &dyn Fn(&str) -> Option<String>, audience: &str) -> Result<String> {
    let base = get("ACTIONS_ID_TOKEN_REQUEST_URL").context("no ACTIONS_ID_TOKEN_REQUEST_URL")?;
    let bearer = get("ACTIONS_ID_TOKEN_REQUEST_TOKEN").context("no ACTIONS_ID_TOKEN_REQUEST_TOKEN")?;
    let http = crate::http::client(std::time::Duration::from_secs(60))?;
    let response = http
        .get(request_url(&base, audience)?)
        .bearer_auth(bearer)
        .send()
        .context("asking GitHub Actions for an ID token")?;
    let status = response.status();
    let body: serde_json::Value = response.json().unwrap_or_default();
    match body["value"].as_str() {
        Some(token) if status.is_success() => Ok(token.to_string()),
        _ => anyhow::bail!(
            "GitHub Actions gave no ID token (HTTP {status}): the job needs `permissions: id-token: write`, or pass a \
             VisualCI project token"
        ),
    }
}

/// `build create` with GitHub's ID token: the build, with its upload token written to `token_file`.
pub(crate) fn create(options: &BuildOptions, connection: Connection, fork: &ForkArgs) -> Result<client::Build> {
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let api_url = Client::api_url(connection.api_url);
    let id_token = id_token(&env, &api_url)?;
    // An invalid visualci.yml stops the build here, as it does with a token, rather than running with other settings.
    let found = crate::config_file::discover()?;
    let project = connection.project.or_else(|| env("VISUALCI_PROJECT"));
    let mut params = client::git_context(options.environment.as_deref());
    crate::builds::with_options(&mut params, options, "ci".into());
    let client = Client::without_token(Some(api_url))?;
    let answer = match client.post_oidc(&id_token, &body(params, project, found.as_ref())?) {
        Err(e) if not_linked(&e) => {
            eprintln!("visualci: {e}");
            std::process::exit(NOT_LINKED_EXIT);
        }
        answer => answer?,
    };
    built(answer, fork.token_file.as_deref())
}

/// Whether VisualCI refused the ID token because nothing is set up for the repository: no project is linked to it,
/// and none can be made for it (`forge::oidc_projects`). Other refusals (a fork's pull request, an outsider's event, a
/// project the App can't see) say something else.
fn not_linked(e: &anyhow::Error) -> bool {
    let e = e.to_string();
    e.contains("HTTP 403") && e.contains("no VisualCI project is linked to")
}

/// What `create` sends: the build with the repository's visualci.yml, as a token's build has it (without it, its
/// ignore rules, thresholds and gallery would be dropped), and the project, named or else the file's.
fn body(
    mut build: serde_json::Value,
    project: Option<String>,
    found: Option<&crate::config_file::Found>,
) -> Result<serde_json::Value> {
    let project = project.or_else(|| found.and_then(|f| f.config.project.clone()));
    if let Some(found) = found {
        build["config"] = found.sent()?;
        if let Some(w) = found.newer_warning() {
            eprintln!("visualci: warning: {w}");
        }
    }
    Ok(json!({ "build": build, "project": project }))
}

/// The build a sign-in without a project token made (a fork pull request's, a run's ID token's): its upload token
/// written to `token_file`, and its warnings printed.
pub(crate) fn built(mut answer: serde_json::Value, token_file: Option<&Path>) -> Result<client::Build> {
    let token =
        answer["upload_token"].take().as_str().map(str::to_string).context("the server sent no upload token")?;
    let build: client::Build = serde_json::from_value(answer)?;
    for w in &build.warnings {
        eprintln!("visualci: warning: {w}");
    }
    match token_file {
        Some(path) => std::fs::write(path, &token).with_context(|| format!("writing {}", path.display()))?,
        None => eprintln!("visualci: the build's upload token wasn't kept: pass --token-file to upload to it"),
    }
    Ok(build)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_wins_then_an_explicit_fork_proof_then_the_id_token() {
        assert_eq!(sign_in(true, true, true), SignIn::Token);
        assert_eq!(sign_in(false, true, false), SignIn::Oidc);
        assert_eq!(sign_in(false, true, true), SignIn::ForkPr, "--fork-pr is asked for by name");
        assert_eq!(sign_in(false, false, true), SignIn::ForkPr);
        assert_eq!(sign_in(false, false, false), SignIn::Token, "which says what's missing");
    }

    #[test]
    fn only_a_refusal_for_a_repository_with_nothing_set_up_is_not_linked() {
        let refusal = |m: &str| anyhow::anyhow!("/api/v1/builds/oidc: HTTP 403 Forbidden: {m}");
        assert!(not_linked(&refusal(
            "no VisualCI project is linked to someone/site (GitHub repository id 7) yet, and VisualCI's GitHub App isn't \
             installed on its owner"
        )));
        assert!(!not_linked(&refusal("pull request #4 comes from a fork, which gets no build for an ID token")));
        assert!(!not_linked(&anyhow::anyhow!(
            "/api/v1/builds/oidc: HTTP 401 Unauthorized: no VisualCI project is linked to someone/site"
        )));
    }

    #[test]
    fn an_id_token_needs_both_runner_variables() {
        let both = |k: &str| {
            matches!(k, "ACTIONS_ID_TOKEN_REQUEST_URL" | "ACTIONS_ID_TOKEN_REQUEST_TOKEN").then(|| "x".into())
        };
        let url_only = |k: &str| (k == "ACTIONS_ID_TOKEN_REQUEST_URL").then(|| "x".into());
        assert!(available(&both));
        assert!(!available(&url_only));
        assert!(!available(&|_| None));
    }

    #[test]
    fn the_build_carries_visualci_yml_and_its_project() {
        let config: visualci_core::config::Config =
            serde_norway::from_str("project: acme/web\nthreshold: 0.2\n").expect("a visualci.yml");
        let newer = json!({ "zeta": 1 }).as_object().cloned().unwrap_or_default();
        let found = crate::config_file::Found { path: "visualci.yml".into(), config, newer };
        let sent = body(json!({ "commit": "abc" }), None, Some(&found)).expect("a body");
        assert_eq!(sent["build"]["config"]["zeta"], 1, "a key this CLI doesn't know goes as written");
        assert_eq!(sent["build"]["commit"], "abc");
        assert_eq!(sent["build"]["config"]["threshold"], 0.2);
        assert_eq!(sent["project"], "acme/web", "the file's project when none is named");

        let named = body(json!({}), Some("acme/api".into()), None).expect("a body");
        assert_eq!(named["project"], "acme/api");
        assert!(named["build"].get("config").is_none(), "no file, no config");
    }

    #[test]
    fn the_audience_is_added_to_the_runner_s_url() {
        let url = request_url(
            "https://pipelines.actions.githubusercontent.com/abc/idtoken?api-version=2.0",
            "https://api.visualci.com",
        )
        .expect("a URL");
        assert_eq!(
            url.as_str(),
            "https://pipelines.actions.githubusercontent.com/abc/idtoken?api-version=2.0&audience=https%3A%2F%2Fapi.visualci.com"
        );
    }
}
