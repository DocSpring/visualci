//! CircleCI: the files a pipeline's jobs stored with `store_artifacts` under a `visualci-results*` destination. Each
//! job, and each parallel container of one, is its own results folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use reqwest::Url;
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;

use super::archive::Budget;
use super::{ARTIFACT_PREFIX, Fetched};

pub struct Circle {
    /// `https://circleci.com/api/v2`.
    pub api: String,
    pub token: String,
    /// Only this suite's folder ([`super::is_results`]).
    pub suite: Option<String>,
    /// The hosts the token may go to (each, or a subdomain of it): the API's, and where CircleCI stores artifacts.
    pub token_hosts: Vec<String>,
    pub http: Client,
}

/// Which part of a pipeline to fetch.
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    /// The newest pipeline on `branch` built from `sha`.
    Commit {
        branch: String,
        sha: String,
    },
    Pipeline(u64),
    Workflow(String),
    Job(u64),
}

/// A CircleCI token: `$CIRCLE_TOKEN`, `$CIRCLECI_TOKEN`, else the `token:` in `~/.circleci/cli.yml`.
pub fn token(env: &dyn Fn(&str) -> Option<String>, home: Option<&Path>) -> Option<String> {
    if let Some(t) = ["CIRCLE_TOKEN", "CIRCLECI_TOKEN"].iter().find_map(|k| env(k).filter(|v| !v.trim().is_empty())) {
        return Some(t.trim().to_string());
    }
    let text = std::fs::read_to_string(home?.join(".circleci/cli.yml")).ok()?;
    text.lines().find_map(|l| {
        let t = l.strip_prefix("token:")?.trim().trim_matches(|c| c == '"' || c == '\'');
        (!t.is_empty()).then(|| t.to_string())
    })
}

/// A CircleCI link's project slug (`gh/<owner>/<repo>`, or `circleci/<org id>/<project id>`) and what it names:
/// `https://app.circleci.com/pipelines/github/<owner>/<repo>/<number>[/workflows/<id>[/jobs/<number>]]`.
pub fn parse_run_url(url: &Url) -> Option<(String, Target)> {
    let parts: Vec<&str> = url.path_segments()?.filter(|p| !p.is_empty()).collect();
    let ["pipelines", vcs, org, repo, rest @ ..] = parts.as_slice() else { return None };
    let vcs = match *vcs {
        "github" | "gh" => "gh",
        "bitbucket" | "bb" => "bb",
        other => other,
    };
    let slug = format!("{vcs}/{org}/{repo}");
    let target = match rest {
        [number] => Target::Pipeline(number.parse().ok()?),
        [_, "workflows", id] if is_id(id) => Target::Workflow((*id).to_string()),
        [_, "workflows", _, "jobs", n, ..] => Target::Job(n.parse().ok()?),
        _ => return None,
    };
    Some((slug, target))
}

#[derive(Deserialize)]
struct Page {
    items: Vec<Value>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Artifact {
    path: String,
    node_index: u32,
    url: String,
}

fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

impl Circle {
    fn may_carry_token(&self, url: &Url) -> bool {
        let host = url.host_str().unwrap_or_default();
        (url.scheme() == "https" || Url::parse(&self.api).is_ok_and(|a| a.origin() == url.origin()))
            && self.token_hosts.iter().any(|h| host == h || host.ends_with(&format!(".{h}")))
    }

    fn get(&self, url: &str) -> Result<reqwest::blocking::Response> {
        let parsed = Url::parse(url).with_context(|| format!("CircleCI: the address {url}"))?;
        let mut request = self.http.get(parsed.clone());
        if self.may_carry_token(&parsed) {
            request = request.header("Circle-Token", &self.token);
        }
        let mut response = request
            .send()
            .map_err(reqwest::Error::without_url)
            .with_context(|| format!("CircleCI: GET {}", parsed.path()))?;
        if response.status().is_redirection() {
            // Followed once, by hand and without the token: `http` follows no redirects, since it would send the
            // Circle-Token header on to wherever one points.
            let location = response.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or_default();
            let target = parsed.join(location).context("CircleCI: a redirect")?;
            if target.scheme() != "https" && parsed.scheme() == "https" {
                bail!("CircleCI redirected {} to a plain http address", parsed.path());
            }
            response = self
                .http
                .get(target)
                .send()
                .map_err(reqwest::Error::without_url)
                .with_context(|| format!("CircleCI: GET {}", parsed.path()))?;
        }
        let status = response.status();
        if !status.is_success() {
            let body: String = response.text().unwrap_or_default().chars().take(300).collect();
            let hint = if status.as_u16() == 401 || status.as_u16() == 404 {
                " (check CIRCLE_TOKEN, CIRCLECI_TOKEN or ~/.circleci/cli.yml, and that it can read this project)"
            } else {
                ""
            };
            bail!("CircleCI answered {status} for {}{hint}: {body}", parsed.path());
        }
        Ok(response)
    }

    fn items(&self, path: &str, query: &[(&str, &str)], pages: usize) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..pages {
            let mut url = Url::parse(&format!("{}{path}", self.api)).context("CircleCI: an address")?;
            if !query.is_empty() {
                url.query_pairs_mut().extend_pairs(query);
            }
            if let Some(t) = &token {
                url.query_pairs_mut().append_pair("page-token", t);
            }
            let page: Page = self.get(url.as_str())?.json().context("CircleCI: reading its answer")?;
            out.extend(page.items);
            match page.next_page_token {
                Some(t) if !t.is_empty() => token = Some(t),
                _ => break,
            }
        }
        Ok(out)
    }

    /// The pipeline's id and number for `target`, or the jobs to fetch directly.
    fn pipeline(&self, slug: &str, target: &Target) -> Result<Value> {
        match target {
            Target::Commit { branch, sha } => {
                let pipelines = self.items(&format!("/project/{slug}/pipeline"), &[("branch", branch)], 3)?;
                pipelines
                    .into_iter()
                    .find(|p| p.pointer("/vcs/revision").and_then(Value::as_str) == Some(sha.as_str()))
                    .with_context(|| {
                        format!(
                            "CircleCI has no pipeline for {} on {branch}: push it, or name a run with --run",
                            &sha[..sha.len().min(12)]
                        )
                    })
            }
            Target::Pipeline(n) => Ok(self.get(&format!("{}/project/{slug}/pipeline/{n}", self.api))?.json()?),
            _ => unreachable!("workflows and jobs have no pipeline lookup"),
        }
    }

    /// The jobs `target` covers, by number, refusing while any of their workflows is still running.
    fn jobs(&self, slug: &str, target: &Target) -> Result<(Vec<u64>, String, Value)> {
        let pipeline_by_id = |id: &Value| -> Result<Value> {
            let id = id_of(&serde_json::json!({ "id": id }))?;
            Ok(self.get(&format!("{}/pipeline/{id}", self.api))?.json::<Value>()?)
        };
        let (workflows, url, p) = match target {
            Target::Job(n) => {
                let job = self.get(&format!("{}/project/{slug}/job/{n}", self.api))?.json::<Value>()?;
                let p = pipeline_by_id(job.pointer("/pipeline/id").unwrap_or(&Value::Null))?;
                return Ok((vec![*n], text(&job, "web_url"), p));
            }
            Target::Workflow(id) => {
                let w = self.get(&format!("{}/workflow/{id}", self.api))?.json::<Value>()?;
                let p = pipeline_by_id(w.get("pipeline_id").unwrap_or(&Value::Null))?;
                (vec![w], app_url(slug, &text(&p, "number")), p)
            }
            _ => {
                let p = self.pipeline(slug, target)?;
                let workflows = self.items(&format!("/pipeline/{}/workflow", id_of(&p)?), &[], 5)?;
                (workflows, app_url(slug, &text(&p, "number")), p)
            }
        };
        if let Some(w) =
            workflows.iter().find(|w| matches!(text(w, "status").as_str(), "running" | "failing" | "on_hold"))
        {
            bail!(
                "the workflow {} is still {}: fetch its results when it has finished ({url})",
                text(w, "name"),
                text(w, "status").replace('_', " ")
            );
        }
        let mut jobs = Vec::new();
        for w in &workflows {
            for job in self.items(&format!("/workflow/{}/job", id_of(w)?), &[], 10)? {
                if let Some(n) = job.get("job_number").and_then(Value::as_u64) {
                    jobs.push(n);
                }
            }
        }
        Ok((jobs, url, p))
    }

    /// Downloads the results files of `target`'s jobs into a folder per job and container under `dir`.
    pub fn fetch(&self, slug: &str, target: &Target, dir: &Path, budget: &mut Budget) -> Result<Fetched> {
        let (jobs, url, pipeline) = self.jobs(slug, target)?;
        let mut folders: BTreeMap<(u64, u32, String), Vec<(String, String)>> = BTreeMap::new();
        for job in jobs {
            for item in self.items(&format!("/project/{slug}/{job}/artifacts"), &[], 50)? {
                let a: Artifact = serde_json::from_value(item).context("CircleCI: an artifact")?;
                let Some((top, rest)) = a.path.split_once('/') else { continue };
                if super::is_results(top, self.suite.as_deref()) && !rest.is_empty() {
                    folders.entry((job, a.node_index, top.to_string())).or_default().push((rest.to_string(), a.url));
                }
            }
        }
        if folders.is_empty() {
            bail!("{url} stored no artifacts under a `{ARTIFACT_PREFIX}*` destination");
        }
        let mut names = Vec::new();
        for (i, ((job, node, top), files)) in folders.into_iter().enumerate() {
            let into: PathBuf = dir.join(i.to_string());
            std::fs::create_dir(&into)?;
            for (rest, file_url) in files {
                let response = self.get(&file_url)?;
                if response.content_length().is_some_and(|n| n > budget.limits().download) {
                    bail!("{top}/{rest} is larger than visualci fetch takes");
                }
                let mut body = response;
                budget.write(&into, &rest, &mut body).with_context(|| format!("job {job}'s {top}"))?;
            }
            names.push(format!("{top} (job {job}, container {node})"));
        }
        let vcs = |key: &str| pipeline.pointer(&format!("/vcs/{key}")).and_then(Value::as_str).map(str::to_owned);
        let trusted = own_repository(&pipeline);
        Ok(Fetched {
            run: url,
            commit: vcs("revision").unwrap_or_default(),
            artifacts: names,
            event: pipeline.pointer("/trigger/type").and_then(Value::as_str).map(str::to_owned),
            branch: vcs("branch"),
            fork: !trusted,
            trusted,
        })
    }
}

/// Whether a pipeline built its own repository's branch: only when CircleCI names both repositories and they're the
/// same. A missing one may be a fork's.
pub(super) fn own_repository(pipeline: &Value) -> bool {
    let vcs = |key: &str| pipeline.pointer(&format!("/vcs/{key}")).and_then(Value::as_str).map(repository);
    matches!((vcs("origin_repository_url"), vcs("target_repository_url")), (Some(a), Some(b)) if !a.is_empty() && a == b)
}

/// A repository URL as `host/owner/name`, lower case, whether it's written over https or ssh, with `.git` or without.
fn repository(url: &str) -> String {
    let url = url.trim().to_ascii_lowercase();
    let rest = ["https://", "http://", "ssh://", "git://"].iter().find_map(|s| url.strip_prefix(s)).unwrap_or(&url);
    let rest = rest.split_once('@').map_or(rest, |(_, r)| r);
    // scp-like `host:owner/name`, and `host:22/owner/name` over ssh://
    let rest = match rest.split_once(':') {
        Some((host, path)) => {
            let path = path
                .split_once('/')
                .filter(|(port, _)| port.bytes().all(|b| b.is_ascii_digit()))
                .map_or(path, |(_, p)| p);
            format!("{host}/{path}")
        }
        None => rest.to_string(),
    };
    rest.trim_end_matches('/').trim_end_matches(".git").to_string()
}

/// An object's `id`, which goes into an API path: a UUID's letters, digits and dashes only.
fn id_of(v: &Value) -> Result<String> {
    let id = text(v, "id");
    if id.is_empty() || !is_id(&id) {
        bail!("CircleCI sent an id that isn't one: {id:?}");
    }
    Ok(id)
}

/// A workflow or pipeline id: letters, digits and dashes.
pub fn is_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The CircleCI app's link to pipeline `number` of `slug`.
fn app_url(slug: &str, number: &str) -> String {
    let long = slug.replacen("gh/", "github/", 1).replacen("bb/", "bitbucket/", 1);
    format!("https://app.circleci.com/pipelines/{long}/{number}")
}
