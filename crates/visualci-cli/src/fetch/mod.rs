//! `visualci fetch`: downloads what `visualci verify` wrote in a CI run (its results folders, uploaded as
//! `visualci-results*` artifacts) into the local results folder, so the changes can be looked at and approved here
//! (Local VisualCI, sc-12046). GitHub Actions and CircleCI.

mod archive;
mod circleci;
mod github;
mod merge;
#[cfg(test)]
#[path = "fetch_test.rs"]
mod tests;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use reqwest::Url;
use serde::Serialize;
use visualci_core::local::Compiled;
use visualci_core::local::manifest::{MANIFEST, Manifest};

use archive::Budget;
pub use archive::Limits;

/// The name, or start of the name, of a CI artifact that holds a results folder: `visualci-results`, or
/// `visualci-results-<shard>` from each of several jobs.
pub const ARTIFACT_PREFIX: &str = "visualci-results";
/// What fetch writes beside the manifest: where the results came from.
pub const FETCHED: &str = "fetched.json";

/// `visualci fetch`'s arguments.
#[derive(clap::Args)]
pub struct FetchArgs {
    /// A GitHub Actions run, or a CircleCI pipeline, workflow or job, by its link. Default: the newest run for this
    /// checkout's commit.
    #[arg(long, value_name = "URL")]
    pub run: Option<String>,
    /// Only this suite's results: the `visualci-results-<suite>` artifact, as the GitHub Action names it (its `name`
    /// input). Default: every `visualci-results*` artifact of the run, merged as one suite's shards.
    #[arg(long)]
    pub suite: Option<String>,
}

/// Whether an artifact (GitHub) or an artifacts folder (CircleCI) named `name` holds results to fetch.
pub(crate) fn is_results(name: &str, suite: Option<&str>) -> bool {
    match suite {
        Some(suite) => name.strip_prefix(ARTIFACT_PREFIX).and_then(|n| n.strip_prefix('-')) == Some(suite),
        None => name.starts_with(ARTIFACT_PREFIX),
    }
}

/// A repository on a forge, from its remote or a run's link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repo {
    pub host: String,
    pub owner: String,
    pub name: String,
}

/// Where fetched results came from, written to `fetched.json`.
#[derive(Debug, Serialize)]
pub struct Fetched {
    /// The run's link.
    pub run: String,
    /// The commit it built.
    pub commit: String,
    /// The artifacts the results came from.
    pub artifacts: Vec<String>,
    /// What started the run (GitHub's `push`, `pull_request`...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    /// The branch it built.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Whether it may have built a fork's branch: whenever the provider didn't say it was this repository's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fork: bool,
    /// Whether the provider said it built this repository's own branch. Review and report treat a run without it as
    /// a fork's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub trusted: bool,
}

impl Fetched {
    /// "pull_request on fix-header, from a fork", when the provider said.
    fn about(&self) -> Option<String> {
        let mut parts: Vec<String> = self.event.iter().cloned().collect();
        if let Some(b) = &self.branch {
            parts.push(format!("on {b}"));
        }
        let about = parts.join(" ");
        let about = if self.fork { format!("{about}, from a fork") } else { about };
        (!about.is_empty()).then_some(about)
    }
}

/// A run to fetch from.
enum Source {
    Github { repo: Repo, run: Option<u64> },
    Circle { slug: String, target: circleci::Target },
}

fn part_ok(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The repository a git remote points to: `git@host:owner/name.git`, `https://host/owner/name`, `ssh://git@host/...`.
pub fn parse_remote(remote: &str) -> Option<Repo> {
    let remote = remote.trim();
    let (host, path) = if let Some(rest) = remote.split_once("://").map(|(_, r)| r) {
        let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
        rest.split_once('/')?
    } else {
        let rest = remote.rsplit_once('@').map_or(remote, |(_, r)| r);
        rest.split_once(':')?
    };
    let host = host.split(':').next()?.to_ascii_lowercase();
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    let (owner, name) = path.split_once('/')?;
    (part_ok(owner) && part_ok(name) && !host.is_empty()).then(|| Repo { host, owner: owner.into(), name: name.into() })
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git").arg("-C").arg(root).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// The run `--run` names.
fn source_of_url(url: &str) -> Result<Source> {
    let parsed = Url::parse(url).with_context(|| format!("--run {url} isn't a link"))?;
    let host = parsed.host_str().unwrap_or_default();
    if host == "circleci.com" || host.ends_with(".circleci.com") {
        let (slug, target) = circleci::parse_run_url(&parsed).context(
            "--run: a CircleCI link names a pipeline, workflow or job (https://app.circleci.com/pipelines/...)",
        )?;
        if !slug.split('/').all(part_ok) {
            bail!("--run: {slug} isn't a CircleCI project");
        }
        return Ok(Source::Circle { slug, target });
    }
    if parsed.scheme() != "https" {
        bail!("--run: {url} isn't an https link");
    }
    let (repo, id) = github::parse_run_url(&parsed).context(
        "--run takes a GitHub Actions run's link (https://github.com/<owner>/<repo>/actions/runs/<id>) or a CircleCI one",
    )?;
    if !part_ok(&repo.owner) || !part_ok(&repo.name) {
        bail!("--run: {url} doesn't name a repository");
    }
    Ok(Source::Github { repo, run: Some(id) })
}

/// The runs to try for this checkout's commit, GitHub Actions first: each provider the repository has a config for.
fn sources_for_checkout(root: &Path, sha: &str) -> Result<Vec<Source>> {
    let remote = git(root, &["remote", "get-url", "origin"])
        .context("this checkout has no `origin` remote: name the run with --run")?;
    let repo = parse_remote(&remote)
        .with_context(|| format!("can't tell the repository from the remote {remote}: name the run with --run"))?;
    let mut out = Vec::new();
    if root.join(".github/workflows").is_dir() {
        out.push(Source::Github { repo: repo.clone(), run: None });
    }
    if root.join(".circleci/config.yml").is_file() {
        let vcs = match repo.host.as_str() {
            "github.com" => "gh",
            "bitbucket.org" => "bb",
            _ => "",
        };
        let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
        if let (false, Some(branch)) = (vcs.is_empty(), branch) {
            let slug = format!("{vcs}/{}/{}", repo.owner, repo.name);
            out.push(Source::Circle { slug, target: circleci::Target::Commit { branch, sha: sha.to_string() } });
        }
    }
    if out.is_empty() {
        bail!("found no GitHub Actions workflows or CircleCI config in this repository: name the run with --run");
    }
    Ok(out)
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn no_redirects() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .connect_timeout(crate::http::CONNECT_TIMEOUT)
        .timeout(Duration::from_secs(30 * 60))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("visualci-cli/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

/// What a download reads from the environment, so tests can stand in for it.
struct Ctx<'a> {
    env: &'a dyn Fn(&str) -> Option<String>,
    /// The token `gh` holds for a host.
    gh_token: &'a dyn Fn(&str) -> Option<String>,
    /// This checkout's branch, to prefer its own runs.
    branch: Option<String>,
    /// Only this suite's results (`--suite`).
    suite: Option<String>,
}

/// Downloads `source`'s results folders, each into a folder of its own under `dir`.
fn download(source: &Source, sha: Option<&str>, ctx: &Ctx<'_>, dir: &Path, budget: &mut Budget) -> Result<Fetched> {
    match source {
        Source::Github { repo, run } => {
            let token = github::token(ctx.env, &repo.host, ctx.gh_token).with_context(|| {
                if repo.host == "github.com" {
                    "visualci fetch needs a GitHub token to download artifacts: set GITHUB_TOKEN or GH_TOKEN, or `gh auth login`".to_string()
                } else {
                    format!(
                        "no token for {0}: visualci fetch sends GITHUB_TOKEN and GH_TOKEN only to github.com. For a GitHub \
                         Enterprise server, set GH_HOST={0} with GH_ENTERPRISE_TOKEN, or `gh auth login --hostname {0}`",
                        repo.host
                    )
                }
            })?;
            let gh = github::Github {
                api: github::api(ctx.env, &repo.host),
                token,
                suite: ctx.suite.clone(),
                http: no_redirects()?,
            };
            let run = match (run, sha) {
                (Some(id), _) => gh.run(repo, *id)?,
                (None, Some(sha)) => gh.latest_run(repo, sha, ctx.branch.as_deref())?,
                (None, None) => bail!("name the run with --run"),
            };
            gh.fetch(repo, &run, dir, budget)
        }
        Source::Circle { slug, target } => {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let token = circleci::token(ctx.env, home.as_deref()).context(
                "visualci fetch needs a CircleCI token: set CIRCLE_TOKEN or CIRCLECI_TOKEN, or `circleci setup`",
            )?;
            let circle = circleci::Circle {
                api: "https://circleci.com/api/v2".into(),
                token,
                suite: ctx.suite.clone(),
                token_hosts: vec!["circleci.com".into(), "circle-artifacts.com".into()],
                http: no_redirects()?,
            };
            circle.fetch(slug, target, dir, budget)
        }
    }
}

/// `visualci fetch`.
///
/// # Errors
/// No run or results to fetch, a refused download, or the file system.
pub fn run(args: &FetchArgs) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let root = git(&cwd, &["rev-parse", "--show-toplevel"]).map_or(cwd, PathBuf::from);
    let sha = git(&root, &["rev-parse", "HEAD"]);
    let sources = match &args.run {
        Some(url) => vec![source_of_url(url)?],
        None => sources_for_checkout(&root, sha.as_deref().context("this checkout has no commit yet")?)?,
    };
    let layout = crate::offline::verify::layout()?;
    let branch = git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let ctx = Ctx { env: &env, gh_token: &github::gh_auth_token, branch, suite: args.suite.clone() };
    let mut errors = Vec::new();
    for source in &sources {
        let fetched = crate::client::timed(
            || "downloaded and merged the run's results".into(),
            || {
                fetch_into(&layout.base, &layout.results, &layout.mappings, Limits::DEFAULT, |dir, budget| {
                    crate::client::timed(
                        || "downloaded the run's artifacts".into(),
                        || download(source, sha.as_deref(), &ctx, dir, budget),
                    )
                })
            },
        );
        match fetched {
            Ok((fetched, manifest)) => {
                summary(&fetched, &manifest, &layout.base, &layout.results, sha.as_deref());
                return Ok(());
            }
            Err(e) => errors.push(format!("{e:#}")),
        }
    }
    bail!("{}", errors.join("\n"))
}

fn summary(fetched: &Fetched, manifest: &Manifest, base: &Path, results: &Path, sha: Option<&str>) {
    let snapshots = manifest.snapshots.len();
    let shown = results.strip_prefix(base).unwrap_or(results).display();
    let noun = if snapshots == 1 { "snapshot" } else { "snapshots" };
    let state = match manifest.waiting().count() {
        0 => "all matched their references".to_string(),
        n => format!("{n} waiting for approval"),
    };
    println!("visualci fetch: {snapshots} {noun} from {} ({state}), in {shown}.", fetched.run);
    if let Some(about) = fetched.about() {
        println!("  The run: {about}.");
    }
    if let Some(sha) = sha
        && !fetched.commit.is_empty()
        && fetched.commit != sha
    {
        eprintln!(
            "visualci fetch: the run built {}; this checkout is at {}.",
            fetched.commit.get(..12).unwrap_or(&fetched.commit),
            sha.get(..12).unwrap_or(sha)
        );
    }
}

/// Downloads with `download` into a new folder beside `results`, merges its results folders into one ([`merge`]),
/// and only then replaces `results` with it. Returns where they came from and the
/// merged manifest.
///
/// # Errors
/// A download, a manifest the mappings refuse, a `results` that isn't a results folder, or one that is or sits under
/// a symbolic link inside `base`.
fn fetch_into(
    base: &Path,
    results: &Path,
    mappings: &[Compiled],
    limits: Limits,
    download: impl FnOnce(&Path, &mut Budget) -> Result<Fetched>,
) -> Result<(Fetched, Manifest)> {
    let refuse_links = || visualci_core::local::refuse_links(base, results).map_err(anyhow::Error::msg);
    refuse_links()?;
    let parent = results.parent().context("the results folder has no parent")?;
    std::fs::create_dir_all(parent).with_context(|| format!("making {}", parent.display()))?;
    let staging = tempfile::Builder::new().prefix(".visualci-fetch-").tempdir_in(parent)?;
    let (artifacts, merged) = (staging.path().join("artifacts"), staging.path().join("results"));
    std::fs::create_dir(&artifacts)?;
    std::fs::create_dir(&merged)?;
    let mut budget = Budget::new(limits);
    let fetched = download(&artifacts, &mut budget)?;

    let mut folders: Vec<(usize, PathBuf)> = std::fs::read_dir(&artifacts)?
        .filter_map(|e| e.ok())
        .filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, e.path())))
        .collect();
    folders.sort();
    let shards: Vec<(String, PathBuf)> =
        folders.into_iter().zip(&fetched.artifacts).map(|((_, folder), label)| (label.clone(), folder)).collect();
    let manifest = merge::merge(&shards, mappings, &merged)?;
    std::fs::write(merged.join(FETCHED), serde_json::to_string_pretty(&fetched)?)?;

    refuse_links()?;
    if std::fs::symlink_metadata(results).is_ok() {
        refuse_unless_results(results)?;
        std::fs::remove_dir_all(results).with_context(|| format!("replacing {}", results.display()))?;
    }
    std::fs::rename(&merged, results).with_context(|| format!("writing {}", results.display()))?;
    Ok((fetched, manifest))
}

/// Refuses to replace a folder that isn't a results folder: one with files but no manifest.json (visualci.yml's
/// `local.results` pointed at something else).
fn refuse_unless_results(results: &Path) -> Result<()> {
    let empty = std::fs::read_dir(results)
        .with_context(|| format!("reading {}", results.display()))?
        .filter_map(std::result::Result::ok)
        .all(|e| visualci_core::local::manifest::is_bookkeeping(&e.file_name()));
    if !empty && !results.join(MANIFEST).is_file() {
        bail!(
            "{} has files but no {}: it isn't a results folder, so visualci fetch won't replace it",
            results.display(),
            MANIFEST
        );
    }
    Ok(())
}
