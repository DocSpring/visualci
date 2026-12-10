//! `visualci build create --fork-pr`: a build from a fork pull request's GitHub Actions run, which GitHub gives no
//! secrets and so no VisualCI token. The server asks GitHub about the run (the repository, the pull request and the
//! run's id) and answers with the build and a token for that build alone, written to `--token-file` for the steps
//! that upload and finalize. Only for open-source projects on public repositories; anything else is refused with
//! [`REFUSED_EXIT`], which the GitHub Action turns into its skip notice.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::builds::create_build;
use crate::cli::{BuildOptions, Connection};
use crate::client::{self, Client};

/// The exit status when the server refuses a fork build (not an open-source project, a private repository, a run that
/// isn't a fork pull request's): the GitHub Action skips the rest with a notice, as it did before fork builds.
pub(crate) const REFUSED_EXIT: i32 = 3;

#[derive(clap::Args, Default)]
pub(crate) struct ForkArgs {
    /// Without a token, in a fork pull request's GitHub Actions run on a public repository: ask the server to check the
    /// run with GitHub instead (open-source projects only).
    #[arg(long)]
    pub(crate) fork_pr: bool,
    /// With --fork-pr, where to write the build's upload token (for the next steps' VISUALCI_TOKEN).
    #[arg(long, requires = "fork_pr")]
    pub(crate) token_file: Option<PathBuf>,
}

/// `build create`: with a token as always, or with --fork-pr and no token, a fork pull request's build.
pub(crate) fn create(options: &BuildOptions, connection: Connection, fork: &ForkArgs) -> Result<client::Build> {
    let has_token = connection.token.is_some() || std::env::var("VISUALCI_TOKEN").is_ok_and(|t| !t.is_empty());
    if !fork.fork_pr || has_token {
        let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
        return create_build(&client, options);
    }
    let claim =
        claim(&|name| std::env::var(name).ok().filter(|v| !v.is_empty()), &|path| std::fs::read_to_string(path).ok())?;
    let project = connection
        .project
        .or_else(|| std::env::var("VISUALCI_PROJECT").ok().filter(|p| !p.is_empty()))
        .or_else(|| crate::config_file::discover().ok().flatten().and_then(|f| f.config.project));
    let mut params = client::git_context(options.environment.as_deref());
    crate::builds::with_options(&mut params, options, "ci".into());
    let mut fork_claim = claim;
    fork_claim["project"] = json!(project);
    let client = Client::without_token(connection.api_url)?;
    let (build, token) = match client.create_fork_build(&json!({ "fork": fork_claim, "build": params })) {
        Ok(made) => made,
        Err(e) if e.to_string().contains("HTTP 403") => {
            eprintln!("visualci: no build for this fork pull request: {e}");
            std::process::exit(REFUSED_EXIT);
        }
        Err(e) => return Err(e),
    };
    for w in &build.warnings {
        eprintln!("visualci: warning: {w}");
    }
    match &fork.token_file {
        Some(path) => std::fs::write(path, &token).with_context(|| format!("writing {}", path.display()))?,
        None => eprintln!("visualci: the build's upload token wasn't kept: pass --token-file to upload to it"),
    }
    Ok(build)
}

/// What the run says about itself, from GitHub Actions' environment and the event that started it.
fn claim(
    get: &dyn Fn(&str) -> Option<String>,
    read_file: &dyn Fn(&str) -> Option<String>,
) -> Result<serde_json::Value> {
    if get("GITHUB_EVENT_NAME").as_deref() != Some("pull_request") {
        bail!("--fork-pr is for a fork pull request's GitHub Actions run (event pull_request)");
    }
    let event: serde_json::Value = get("GITHUB_EVENT_PATH")
        .and_then(|p| read_file(&p))
        .and_then(|s| serde_json::from_str(&s).ok())
        .context("--fork-pr needs the event GitHub Actions describes in GITHUB_EVENT_PATH")?;
    let pull = &event["pull_request"];
    let (Some(number), Some(commit)) = (pull["number"].as_i64(), pull["head"]["sha"].as_str()) else {
        bail!("the event names no pull request");
    };
    let repository = get("GITHUB_REPOSITORY").context("--fork-pr needs GITHUB_REPOSITORY")?;
    let run_id = get("GITHUB_RUN_ID").context("--fork-pr needs GITHUB_RUN_ID")?;
    Ok(json!({ "repository": repository, "pr_number": number, "commit": commit, "run_id": run_id }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let vars: Vec<(String, String)> = vars.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
        move |name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    const EVENT: &str = r#"{"pull_request":{"number":7,"head":{"sha":"abc"}}}"#;

    #[test]
    fn a_pull_request_run_claims_its_repository_pull_request_commit_and_run() {
        let get = env(&[
            ("GITHUB_EVENT_NAME", "pull_request"),
            ("GITHUB_EVENT_PATH", "/e.json"),
            ("GITHUB_REPOSITORY", "antvis/L7"),
            ("GITHUB_RUN_ID", "99"),
        ]);
        let claim = claim(&get, &|_| Some(EVENT.into())).expect("a claim");
        assert_eq!(claim, json!({ "repository": "antvis/L7", "pr_number": 7, "commit": "abc", "run_id": "99" }));
    }

    #[test]
    fn another_event_or_no_pull_request_is_refused() {
        let push = env(&[("GITHUB_EVENT_NAME", "push"), ("GITHUB_EVENT_PATH", "/e.json")]);
        assert!(claim(&push, &|_| Some(EVENT.into())).is_err());
        let pr = env(&[("GITHUB_EVENT_NAME", "pull_request"), ("GITHUB_EVENT_PATH", "/e.json")]);
        assert!(claim(&pr, &|_| Some("{}".into())).is_err());
    }
}
