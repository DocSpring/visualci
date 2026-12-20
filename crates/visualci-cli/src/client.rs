//! The CI API client: builds, snapshots, uploads.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::json;
use visualci_core::adapters::{self, Framework};
use visualci_core::snapshot_text::Format;

pub const DEFAULT_API_URL: &str = "https://api.visualci.com";

static VERBOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `--verbose`: print how long each step takes.
pub fn set_verbose(on: bool) {
    VERBOSE.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn verbose() -> bool {
    VERBOSE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Run `f`, and with `--verbose` print how long it took.
pub fn timed<T>(label: impl FnOnce() -> String, f: impl FnOnce() -> T) -> T {
    timed_with(f, |_| label())
}

/// Run `f`, and with `--verbose` print how long it took, with a label made from what it returned.
pub fn timed_with<T>(f: impl FnOnce() -> T, label: impl FnOnce(&T) -> String) -> T {
    if !verbose() {
        return f();
    }
    let start = Instant::now();
    let out = f();
    eprintln!("visualci: {} ({} ms)", label(&out), start.elapsed().as_millis());
    out
}

/// `f` over every item on all the machine's cores, results in the items' order. An error stops the run and the
/// first failing item's error (in order) is returned.
pub fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(items.len());
    if threads <= 1 {
        return items.iter().map(&f).collect();
    }
    let f = &f;
    std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(items.len().div_ceil(threads))
            .map(|part| scope.spawn(move || part.iter().map(f).collect::<Result<Vec<R>>>()))
            .collect();
        let mut out = Vec::with_capacity(items.len());
        for h in handles {
            out.extend(h.join().map_err(|_| anyhow::anyhow!("a hashing thread panicked"))??);
        }
        Ok(out)
    })
}

#[derive(Clone)]
pub struct Client {
    api_url: String,
    token: String,
    /// `org/project`, sent with a personal access token (from `visualci login`), which isn't tied to one project.
    project: Option<String>,
    http: reqwest::blocking::Client,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Build {
    pub id: String,
    pub number: i32,
    pub project: String,
    pub state: String,
    pub review_state: String,
    pub conclusion: Option<String>,
    pub ci_mode: String,
    #[serde(default)]
    pub warnings: Vec<String>,
    pub passed: Option<bool>,
    pub stats: serde_json::Value,
    pub error: Option<String>,
    pub url: String,
    /// Why the build can't be compared (its organization is out of credits): `reason`, `message` to pass on, and the
    /// `fixes`. `resolved: true` when it has credits again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<serde_json::Value>,
}

impl Build {
    /// The sentence to show a person when the build can't be compared for credits, if it can't.
    pub fn blocked_message(&self) -> Option<&str> {
        let b = self.blocked.as_ref()?;
        if b["resolved"] == true {
            return None;
        }
        b["message"].as_str()
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub name: String,
    pub platform: String,
    /// The file. A snapshot split out of a test framework's snapshot file has its `content` instead, and this is
    /// the file it came from.
    pub path: PathBuf,
    pub threshold: Option<f64>,
    pub engine: Option<String>,
    /// Text: `text`, `json` or `html`, overriding the file's extension.
    pub format: Option<String>,
    pub content: Option<Vec<u8>>,
    /// Text: values to ignore in this snapshot only, `{json_paths, text_patterns}`.
    pub ignore: Option<serde_json::Value>,
    /// What the snapshot carries for VisualCI (`meta`): a derived snapshot's `derived_rects`.
    pub meta: Option<serde_json::Value>,
    /// The test crashed before it wrote the file (`visualci fail`, or a manifest entry with `error` and no `path`):
    /// sent with this message and no file, so the build shows the snapshot as failed under its own name.
    pub error: Option<String>,
    /// A failure's kind (`document`, `image` or `text`): else from the name's extension, else a document.
    pub kind: Option<String>,
}

/// "building the archive: 120 of 600 files" from a building download's `progress` (`{files, total}`; total is null
/// while the server is still counting), or None when it has none.
fn download_progress(download: &serde_json::Value) -> Option<String> {
    let progress = download.get("progress").filter(|p| p.is_object())?;
    let files = progress["files"].as_u64().unwrap_or(0);
    Some(match progress["total"].as_u64() {
        Some(total) => format!("building the archive: {files} of {total} files"),
        None => "building the archive: counting the files".to_string(),
    })
}

impl Client {
    /// The API's base URL: the argument, else `$VISUALCI_API_URL`, else production.
    pub fn api_url(arg: Option<String>) -> String {
        arg.or_else(|| std::env::var("VISUALCI_API_URL").ok().filter(|u| !u.is_empty()))
            .unwrap_or_else(|| DEFAULT_API_URL.to_string())
            .trim_end_matches('/')
            .to_string()
    }

    /// A client with the token from `--token`, else `$VISUALCI_TOKEN`, else the one `visualci login` stored. A
    /// personal token also needs the project: `--project`, else `$VISUALCI_PROJECT`, else visualci.yml's `project`.
    pub fn from_env(api_url: Option<String>, token: Option<String>, project: Option<String>) -> Result<Self> {
        let api_url = Self::api_url(api_url);
        let token = token
            .or_else(|| std::env::var("VISUALCI_TOKEN").ok().filter(|t| !t.is_empty()))
            .or_else(|| crate::credentials::load(&api_url))
            .or_else(|| crate::stability::capture_dir().map(|_| String::new()))
            .with_context(|| {
                if std::env::var("GITHUB_ACTIONS").is_ok_and(|v| v == "true") {
                    "set VISUALCI_TOKEN (a project token, vci_...), or give the job `permissions: id-token: write` \
                     and create the build with `visualci build create --token-file <file>`, which signs in with \
                     GitHub's ID token"
                } else {
                    "set VISUALCI_TOKEN (a project token, vci_...), pass --token, or run `visualci login`"
                }
            })?;
        let project = project
            .or_else(|| std::env::var("VISUALCI_PROJECT").ok().filter(|p| !p.is_empty()))
            .or_else(|| crate::config_file::discover().ok().flatten().and_then(|f| f.config.project));
        let http = crate::http::client(Duration::from_secs(300))?;
        Ok(Self { api_url, token, project, http })
    }

    /// A client without a token, for the one request that needs none: a fork pull request's build (`fork_pr`).
    pub fn without_token(api_url: Option<String>) -> Result<Self> {
        let http = crate::http::client(Duration::from_secs(300))?;
        Ok(Self { api_url: Self::api_url(api_url), token: String::new(), project: None, http })
    }

    /// `POST /api/v1/builds/fork`, with no token: a challenge to prove, or (with `proof`) the build and its token.
    pub fn post_fork(&self, body: &serde_json::Value) -> Result<serde_json::Value> {
        let path = "/api/v1/builds/fork";
        let url = format!("{}{path}", self.api_url);
        // Sent once: a lost answer's retry would find the build already made, and get no token
        timed(|| format!("POST {path}"), || read(self.http.post(&url).json(body).send()?, path))
    }

    /// `POST /api/v1/builds/oidc`, with a GitHub Actions ID token as the bearer token: the run's build (made, or
    /// joined) and a token for its uploads. Safe to send again (the run's jobs share one build), so a connection that
    /// failed or a gateway error is tried again, up to three times; a refusal or a limit isn't.
    pub fn post_oidc(&self, id_token: &str, body: &serde_json::Value) -> Result<serde_json::Value> {
        let path = "/api/v1/builds/oidc";
        let url = format!("{}{path}", self.api_url);
        timed(
            || format!("POST {path}"),
            || {
                let mut attempt = 1;
                loop {
                    match crate::ci_job::sent_with(self.http.post(&url).bearer_auth(id_token).json(body)).send() {
                        Ok(r) if r.status().is_server_error() && attempt < 3 => {}
                        Ok(r) => return read(r, path),
                        Err(e) if (e.is_timeout() || e.is_connect() || e.is_request()) && attempt < 3 => {}
                        Err(e) => return Err(e.into()),
                    }
                    std::thread::sleep(jitter(backoff(attempt)));
                    attempt += 1;
                }
            },
        )
    }

    /// A request with the token, the project for a personal token, and the CI job it comes from (`ci_job`).
    fn authed(&self, request: reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder {
        let request = crate::ci_job::sent_with(request.bearer_auth(&self.token));
        match &self.project {
            Some(p) if self.token.starts_with("vcu_") => request.header("x-visualci-project", p),
            _ => request,
        }
    }

    fn post(&self, path: &str, body: &serde_json::Value) -> Result<serde_json::Value> {
        timed(
            || format!("POST {path}"),
            || self.send_api(path, || self.authed(self.http.post(format!("{}{path}", self.api_url))).json(body)),
        )
    }

    fn get(&self, path: &str) -> Result<serde_json::Value> {
        timed(
            || format!("GET {path}"),
            || self.send_api(path, || self.authed(self.http.get(format!("{}{path}", self.api_url)))),
        )
    }

    /// Send one API request, trying again while the server can't be reached: a 429, a gateway's 502, 503, 504 or
    /// Cloudflare's 520 to 527 and 530 (a deploy restarting the server answers "no healthy upstream", 4 Dec 2026: an
    /// upload stopped after six batches and the build never finished; a 525 from inside Cloudflare failed a snapshot
    /// upload, 9 Dec 2026), or a connection that failed, was reset or timed out (connecting gives up after
    /// `http::CONNECT_TIMEOUT`). Each message names Cloudflare's ray ID when there is one, for a support case. Up to ten tries over about a minute of waits, longer than a deploy
    /// takes, waiting as `Retry-After` asks. Every API call is safe to repeat: builds are created with a nonce,
    /// snapshots are upserted by name, and finalizing twice answers the build.
    fn send_api(
        &self,
        path: &str,
        request: impl Fn() -> reqwest::blocking::RequestBuilder,
    ) -> Result<serde_json::Value> {
        const TRIES: u32 = 10;
        let mut attempt = 1;
        loop {
            let wait = match request().send() {
                Ok(response) if gateway_retryable(response.status()) && attempt < TRIES => {
                    let wait = jitter(retry_after(&response).unwrap_or_else(|| backoff(attempt)));
                    eprintln!(
                        "visualci: {path}: {}{} (try {attempt} of {TRIES}), trying again in {:.1} s",
                        response.status(),
                        ray(&response),
                        wait.as_secs_f64()
                    );
                    wait
                }
                Ok(response) => return read(response, path),
                // A request that failed on the way (a connection reset, a stream cut off) never got an answer
                Err(e) if (e.is_timeout() || e.is_connect() || e.is_request()) && attempt < TRIES => {
                    let wait = jitter(backoff(attempt));
                    eprintln!(
                        "visualci: {path}: {e} (try {attempt} of {TRIES}), trying again in {:.1} s",
                        wait.as_secs_f64()
                    );
                    wait
                }
                Err(e) => return Err(e.into()),
            };
            std::thread::sleep(wait);
            attempt += 1;
        }
    }

    /// The MCP server: `$VISUALCI_MCP_URL`, else the API's URL with its `api.` host renamed `mcp.` (production), else
    /// the API's own host (a development server answers both).
    fn mcp_url(&self) -> String {
        if let Ok(url) = std::env::var("VISUALCI_MCP_URL")
            && !url.is_empty()
        {
            return url;
        }
        mcp_url_for(&self.api_url)
    }

    /// Call one of the MCP server's tools (`get_build`, `review`...) with this client's token, the same call an agent
    /// makes, and return its result: `content` (text and images), `structuredContent` and `isError`. A personal
    /// token also sends the project.
    pub fn tool(&self, name: &str, mut arguments: serde_json::Value) -> Result<serde_json::Value> {
        if let Some(project) = &self.project
            && !self.token.starts_with("vci_")
        {
            arguments["project"] = json!(project);
        }
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        });
        let response = self
            .http
            .post(self.mcp_url())
            .bearer_auth(&self.token)
            .header("accept", "application/json, text/event-stream")
            .header("x-agent", concat!("visualci-cli/", env!("CARGO_PKG_VERSION")))
            .json(&body)
            .send()?;
        let mut value = read(response, name)?;
        if let Some(error) = value.get("error") {
            bail!("{name}: {}", error["message"].as_str().map_or_else(|| error.to_string(), str::to_string));
        }
        Ok(value["result"].take())
    }

    pub fn create_build(&self, params: &serde_json::Value) -> Result<Build> {
        Ok(serde_json::from_value(self.post("/api/v1/builds", params)?)?)
    }

    /// Record a gallery version at a commit (`POST /api/v1/versions`): its key, label, commit and manifest URL.
    pub fn record_version(&self, params: &serde_json::Value) -> Result<serde_json::Value> {
        self.post("/api/v1/versions", params)
    }

    pub fn build(&self, id: &str) -> Result<Build> {
        Ok(serde_json::from_value(self.get(&format!("/api/v1/builds/{id}"))?)?)
    }

    /// A tar.zst of a build's images (`POST /api/v1/builds/{build}/downloads`), waited for until it's ready: the
    /// download with its `url`, `files`, `bytes` and `summary`. `filter` is `{state, sides, glob}`. The server builds
    /// the archive in the background and reuses a ready one of the same filter for an hour, so asking again after a
    /// timeout picks it up.
    pub fn download(&self, build: &str, filter: &serde_json::Value, timeout: Duration) -> Result<serde_json::Value> {
        let deadline = Instant::now() + timeout;
        let mut download = self.post(&format!("/api/v1/builds/{build}/downloads"), filter)?;
        let mut said = String::new();
        loop {
            match download["state"].as_str() {
                Some("ready") => return Ok(download),
                Some("failed") => bail!("{}", download["error"].as_str().unwrap_or("building the archive failed")),
                _ => {}
            }
            // The server's progress while it builds the archive, once each time it moves
            if let Some(line) = download_progress(&download)
                && line != said
            {
                eprintln!("visualci: {line}");
                said = line;
            }
            if Instant::now() >= deadline {
                bail!(
                    "the archive still wasn't ready after {} s: run the command again to pick it up when it is",
                    timeout.as_secs()
                );
            }
            std::thread::sleep(Duration::from_secs(2).min(deadline.saturating_duration_since(Instant::now())));
            let id = download["id"].as_str().context("the download has no id")?.to_string();
            download = self.get(&format!("/api/v1/downloads/{id}"))?;
        }
    }

    /// Fetch a ready download's archive from its (presigned) URL and unpack it into `dir`, streaming: the archive is
    /// never held whole. Returns the files written, relative to `dir`.
    pub fn unpack_download(&self, url: &str, dir: &Path) -> Result<Vec<PathBuf>> {
        let response = self
            .http
            .get(url)
            // Up to about 2 GB: longer than an API call's limit
            .timeout(Duration::from_secs(3600))
            .send()?;
        let status = response.status();
        if !status.is_success() {
            bail!("downloading the archive: {status}");
        }
        visualci_core::bundle::unpack(response, dir).context("unpacking the archive")
    }

    /// Finalize a shard (or the whole build). `allow_empty`: the build may have no snapshots on purpose; otherwise
    /// one that was sent none fails. `empty_reason` says why (and implies `allow_empty`).
    pub fn finalize(
        &self,
        id: &str,
        shard: Option<i32>,
        allow_empty: bool,
        empty_reason: Option<&str>,
    ) -> Result<Build> {
        let mut body = json!({ "shard": shard, "allow_empty": allow_empty });
        // Only when there's one: a server from before empty_reason refuses a field it doesn't know
        if let Some(reason) = empty_reason {
            body["empty_reason"] = json!(reason);
        }
        Ok(serde_json::from_value(self.post(&format!("/api/v1/builds/{id}/finalize"), &body)?)?)
    }

    /// Tell the server the build's job is still working on it (sc-8896): `visualci test` calls it while the tests run,
    /// so a suite that sends nothing for longer than the project's receive timeout isn't closed as timed out.
    pub fn alive(&self, id: &str) -> Result<()> {
        self.post(&format!("/api/v1/builds/{id}/alive"), &json!({}))?;
        Ok(())
    }

    /// Close a receiving build as failed, with why (sc-8896): the CLI calls it when a command fails after creating or
    /// while sending a build, so the build and its check say what went wrong at once instead of waiting for the
    /// timeout. A build already finalized is left as it is.
    pub fn abort(&self, id: &str, message: &str) -> Result<()> {
        self.post(&format!("/api/v1/builds/{id}/abort"), &json!({ "message": message }))?;
        Ok(())
    }

    /// Compare some of a receiving build's snapshots now. Each comes back with its state (`pending` until its file
    /// and render are ready).
    pub fn compare(&self, id: &str, snapshots: &[(String, String)]) -> Result<Vec<serde_json::Value>> {
        let targets: Vec<_> =
            snapshots.iter().map(|(name, platform)| json!({ "name": name, "platform": platform })).collect();
        let response = self.post(&format!("/api/v1/builds/{id}/compare"), &json!({ "snapshots": targets }))?;
        Ok(response["snapshots"].as_array().cloned().unwrap_or_default())
    }

    pub fn snapshots(&self, id: &str, state: &str) -> Result<serde_json::Value> {
        self.get(&format!("/api/v1/builds/{id}/snapshots?state={state}"))
    }

    /// Register snapshots and upload the files the server doesn't have. Returns (registered, uploaded).
    /// Large suites (sc-8868): send the run's manifest hash and one hash per group of names, and get back which
    /// groups the server needs. Groups that match their baselines are carried forward on the server.
    pub fn check_groups(
        &self,
        build_id: &str,
        entries: &[visualci_core::manifest::Entry],
        group_depth: Option<u32>,
    ) -> Result<GroupCheck> {
        use visualci_core::manifest;
        let grouping = group_depth.map_or(manifest::Grouping::default(), |d| manifest::Grouping::Depth(d as usize));
        let groups: Vec<serde_json::Value> = manifest::groups(entries, grouping)
            .into_iter()
            .map(|g| json!({ "key": g.key, "hash": g.hash, "count": g.count }))
            .collect();
        let body = json!({
            "manifest_hash": manifest::manifest_hash(entries),
            "group_depth": group_depth,
            "groups": groups,
            // Images' entries hold their files' hashes (`entry_of`), not pixel fingerprints.
            "image_hash": "sha256",
        });
        Ok(serde_json::from_value(self.post(&format!("/api/v1/builds/{build_id}/groups"), &body)?)?)
    }
}

fn read(response: reqwest::blocking::Response, path: &str) -> Result<serde_json::Value> {
    let status = response.status();
    let ray = ray(&response);
    let text = response.text()?;
    if !status.is_success() {
        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v["description"].as_str().or(v["error"].as_str()).map(str::to_string))
            .unwrap_or(text);
        bail!("{path}: HTTP {status}{ray}: {message}");
    }
    Ok(serde_json::from_str(&text)?)
}

/// The MCP server's URL for an API URL: `https://api.visualci.com` serves MCP at `https://mcp.visualci.com/mcp`; any
/// other host at its own `/mcp`.
pub fn mcp_url_for(api_url: &str) -> String {
    let api_url = api_url.trim_end_matches('/');
    match api_url.split_once("://") {
        Some((scheme, rest)) if rest.starts_with("api.") => format!("{scheme}://mcp.{}/mcp", &rest[4..]),
        _ => format!("{api_url}/mcp"),
    }
}

/// What the server's answer to `check_groups` says.
#[derive(Debug, Deserialize)]
pub struct GroupCheck {
    /// The whole manifest matched this build's: nothing needs sending.
    pub same_as_build: Option<i32>,
    pub changed: Vec<String>,
    pub unchanged: Vec<String>,
}

#[path = "client_context.rs"]
mod context;
#[path = "client_files.rs"]
mod files;
#[path = "client_upload.rs"]
mod upload;
#[path = "client_wait.rs"]
mod wait;
pub use context::{git_context, running_in_ci};
pub use files::{check_unique, collect, collect_framework_snapshots, folder_prefix};
pub use upload::{classify, empty_as_failed, entry_of, registration};

#[path = "client_retry.rs"]
mod retry;
use retry::{backoff, gateway_retryable, jitter, ray, retry_after, retryable};

#[cfg(test)]
#[path = "client_test.rs"]
pub(crate) mod tests;
