//! GitHub Actions: a run's `visualci-results*` artifacts, each a zip of a results folder.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result, bail};
use reqwest::Url;
use reqwest::blocking::{Client, RequestBuilder, Response};
use serde::Deserialize;

use super::archive::{Budget, extract_zip};
use super::{ARTIFACT_PREFIX, Fetched, Repo};

pub struct Github {
    /// `https://api.github.com`, or a GitHub Enterprise server's `https://<host>/api/v3`.
    pub api: String,
    pub token: String,
    /// Only this suite's artifact ([`super::is_results`]).
    pub suite: Option<String>,
    /// Follows no redirects: the token goes only to `api`.
    pub http: Client,
}

#[derive(Deserialize)]
pub struct Run {
    pub id: u64,
    pub html_url: String,
    pub status: String,
    pub head_sha: String,
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub head_branch: Option<String>,
    #[serde(default)]
    pub head_repository: Option<RunRepository>,
    /// The repository the run belongs to.
    #[serde(default)]
    pub repository: Option<RunRepository>,
}

#[derive(Deserialize)]
pub struct RunRepository {
    pub id: Option<u64>,
}

impl Run {
    /// Whether it built a branch of its own repository, by GitHub's word: its head repository's id is the run's
    /// repository's (ids survive a rename, as names don't). A run whose head repository is missing (a fork since
    /// deleted) isn't.
    pub(super) fn trusted(&self) -> bool {
        let id = |r: &Option<RunRepository>| r.as_ref().and_then(|r| r.id);
        id(&self.head_repository).is_some_and(|head| id(&self.repository) == Some(head))
    }

    /// Whether it may have built another repository's branch (a pull request from a fork).
    fn is_fork(&self) -> bool {
        !self.trusted()
    }

    /// Whether it's this repository's run of `branch`.
    fn ours(&self, branch: Option<&str>) -> bool {
        !self.is_fork() && branch.is_none_or(|b| self.head_branch.as_deref() == Some(b))
    }
}

#[derive(Deserialize)]
struct Runs {
    workflow_runs: Vec<Run>,
}

#[derive(Deserialize)]
struct Artifact {
    id: u64,
    name: String,
    size_in_bytes: u64,
    expired: bool,
}

#[derive(Deserialize)]
struct Artifacts {
    total_count: usize,
    artifacts: Vec<Artifact>,
}

/// The host the environment's GitHub is on: `$GITHUB_SERVER_URL`'s (in GitHub Actions), else `$GH_HOST`.
fn configured_host(env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let server =
        env("GITHUB_SERVER_URL").and_then(|u| Url::parse(&u).ok()).and_then(|u| u.host_str().map(str::to_owned));
    server.or_else(|| env("GH_HOST")).map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty())
}

/// A token for the GitHub on `host`, or `None`. A token from the environment goes only where the environment says it
/// belongs, since a `--run` link names any host (security review F04): `$GITHUB_TOKEN` or `$GH_TOKEN` to github.com,
/// or to the GitHub Enterprise server `$GITHUB_SERVER_URL` or `$GH_HOST` names (`$GH_ENTERPRISE_TOKEN` first there).
/// Otherwise only the token `gh` holds for that very host (`gh_token`, which runs `gh auth token --hostname`).
pub fn token(
    env: &dyn Fn(&str) -> Option<String>,
    host: &str,
    gh_token: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let from_env =
        |keys: &[&str]| keys.iter().find_map(|k| env(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()));
    let found = if host == "github.com" {
        from_env(&["GITHUB_TOKEN", "GH_TOKEN"])
    } else if configured_host(env).as_deref() == Some(host) {
        from_env(&["GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN", "GITHUB_TOKEN", "GH_TOKEN"])
    } else {
        None
    };
    found.or_else(|| gh_token(host))
}

/// The token `gh` holds for `host`, if it's signed in there.
pub fn gh_auth_token(host: &str) -> Option<String> {
    let out = std::process::Command::new("gh").args(["auth", "token", "--hostname", host]).output().ok()?;
    let t = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !t.is_empty()).then_some(t)
}

/// The API for `host`: github.com's, or `$GITHUB_API_URL` when the environment's GitHub is that host, else the
/// Enterprise server's `/api/v3`.
pub fn api(env: &dyn Fn(&str) -> Option<String>, host: &str) -> String {
    if host == "github.com" {
        return "https://api.github.com".into();
    }
    match env("GITHUB_API_URL").filter(|_| configured_host(env).as_deref() == Some(host)) {
        Some(url) => url.trim_end_matches('/').to_string(),
        None => format!("https://{host}/api/v3"),
    }
}

/// The run a GitHub Actions link names: `https://github.com/<owner>/<repo>/actions/runs/<id>`, with or without a job
/// or attempt after it.
pub fn parse_run_url(url: &Url) -> Option<(Repo, u64)> {
    let parts: Vec<&str> = url.path_segments()?.collect();
    match parts.as_slice() {
        [owner, name, "actions", "runs", id, ..] => Some((
            Repo { host: url.host_str()?.to_string(), owner: (*owner).into(), name: (*name).into() },
            id.parse().ok()?,
        )),
        _ => None,
    }
}

impl Github {
    fn get(&self, url: &str) -> RequestBuilder {
        self.http
            .get(url)
            .bearer_auth(&self.token)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
    }

    fn json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T> {
        let url = format!("{}{path}", self.api);
        let response = self.get(&url).send().with_context(|| format!("GitHub: GET {path}"))?;
        let response = checked(response, path)?;
        response.json().with_context(|| format!("GitHub: reading {path}"))
    }

    /// The newest run for `sha` that has VisualCI results, or an error saying why there's none.
    /// The newest run for `sha` that has VisualCI results, preferring this repository's runs of `branch` (another
    /// branch, or a fork's pull request, can build the same commit: security review F06), or an error saying why
    /// there's none.
    pub fn latest_run(&self, repo: &Repo, sha: &str, branch: Option<&str>) -> Result<Run> {
        let path = format!("/repos/{}/{}/actions/runs?head_sha={sha}&per_page=100", repo.owner, repo.name);
        let mut runs = self.json::<Runs>(&path)?.workflow_runs;
        if runs.is_empty() {
            bail!(
                "GitHub Actions has no run for {} (this checkout's commit): push it, or name a run with --run",
                short(sha)
            );
        }
        runs.sort_by_key(|r| (!r.ours(branch), std::cmp::Reverse(r.id)));
        for run in runs {
            if !self.results(repo, run.id)?.is_empty() {
                if !run.ours(branch) {
                    eprintln!(
                        "visualci fetch: no run of {} on this branch has results; using {}{}",
                        short(sha),
                        run.html_url,
                        if run.is_fork() { ", from a fork" } else { "" }
                    );
                }
                return Ok(run);
            }
        }
        bail!(
            "no GitHub Actions run for {} has `{ARTIFACT_PREFIX}*` artifacts: has the run finished, and does it upload \
             visualci verify's results folder?",
            short(sha)
        )
    }

    pub fn run(&self, repo: &Repo, id: u64) -> Result<Run> {
        self.json(&format!("/repos/{}/{}/actions/runs/{id}", repo.owner, repo.name))
    }

    fn results(&self, repo: &Repo, run: u64) -> Result<Vec<Artifact>> {
        let mut out = Vec::new();
        for page in 1.. {
            let path =
                format!("/repos/{}/{}/actions/runs/{run}/artifacts?per_page=100&page={page}", repo.owner, repo.name);
            let list: Artifacts = self.json(&path)?;
            let done = list.artifacts.is_empty() || page * 100 >= list.total_count;
            out.extend(list.artifacts.into_iter().filter(|a| super::is_results(&a.name, self.suite.as_deref())));
            if done {
                break;
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// Downloads the run's results artifacts into a folder each under `dir`.
    pub fn fetch(&self, repo: &Repo, run: &Run, dir: &Path, budget: &mut Budget) -> Result<Fetched> {
        if run.status != "completed" {
            bail!(
                "the run {} is still {}: fetch its results when it has finished",
                run.html_url,
                run.status.replace('_', " ")
            );
        }
        let artifacts = self.results(repo, run.id)?;
        if artifacts.is_empty() {
            bail!("the run {} has no `{ARTIFACT_PREFIX}*` artifacts", run.html_url);
        }
        let mut names = Vec::new();
        for (i, a) in artifacts.iter().enumerate() {
            if a.expired {
                bail!("the run's artifact {} has expired: run the workflow again", a.name);
            }
            if a.size_in_bytes > budget.limits().download {
                bail!("the artifact {} is {} bytes, more than visualci fetch takes", a.name, a.size_in_bytes);
            }
            let mut zip = self.download(repo, a, budget.limits().download)?;
            let into = dir.join(i.to_string());
            std::fs::create_dir(&into)?;
            extract_zip(&mut zip, &into, budget).with_context(|| format!("the artifact {}", a.name))?;
            names.push(a.name.clone());
        }
        Ok(Fetched {
            run: run.html_url.clone(),
            commit: run.head_sha.clone(),
            artifacts: names,
            event: run.event.clone(),
            branch: run.head_branch.clone(),
            fork: run.is_fork(),
            trusted: run.trusted(),
        })
    }

    /// The artifact's zip, in a temporary file. GitHub answers with a redirect to short-lived storage, which is
    /// fetched without the token.
    fn download(&self, repo: &Repo, a: &Artifact, limit: u64) -> Result<std::fs::File> {
        let path = format!("/repos/{}/{}/actions/artifacts/{}/zip", repo.owner, repo.name, a.id);
        let api = format!("{}{path}", self.api);
        let response = self.get(&api).send().with_context(|| format!("GitHub: GET {path}"))?;
        let response = if response.status().is_redirection() {
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .context("GitHub: a redirect with no location")?;
            let target = Url::parse(&api)?.join(location).context("GitHub: the artifact's address")?;
            // Never from https down to http.
            if target.scheme() != "https" && !self.api.starts_with("http://") {
                bail!("GitHub sent the artifact from a plain http address");
            }
            // A fresh request with no Authorization header, wherever it points.
            // Without the address in errors: it's signed, and errors end up in CI logs.
            let storage = self
                .http
                .get(target)
                .send()
                .map_err(reqwest::Error::without_url)
                .context("downloading the artifact")?;
            if !storage.status().is_success() {
                bail!("the artifact's storage answered {} for {}", storage.status(), a.name);
            }
            storage
        } else {
            checked(response, &path)?
        };
        let mut file = tempfile::tempfile()?;
        let n = std::io::copy(&mut response.take(limit + 1), &mut file)
            .map_err(|e| anyhow::anyhow!("downloading the artifact {}: {}", a.name, e.kind()))?;
        if n > limit {
            bail!("the artifact {} is more than {limit} bytes", a.name);
        }
        file.seek(SeekFrom::Start(0))?;
        Ok(file)
    }
}

fn checked(response: Response, what: &str) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body: String = response.text().unwrap_or_default().chars().take(300).collect();
    let hint = match status.as_u16() {
        401 => " (the token was refused: check GITHUB_TOKEN, GH_TOKEN or `gh auth login`)",
        403 | 404 => " (the token can't read this repository's Actions, or it isn't there)",
        _ => "",
    };
    bail!("GitHub answered {status} for {what}{hint}: {body}")
}

fn short(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}
