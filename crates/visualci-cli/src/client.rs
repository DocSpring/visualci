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
const BATCH: usize = 500;
/// At most this many uploads to storage at once. Each PUT waits about a second however small the file (from a US
/// runner, 9 Dec 2026, sc-11751), so 100 new files took 14 s eight at once and 4.5 s 32 at once, with no write refused:
/// the 429s that once capped this came from identical files written together, now uploaded once (sc-9174).
const UPLOADS: usize = 32;
/// A batch needing more new files than this sends them as one bundle (sc-8868): one PUT instead of hundreds.
const BUNDLE_MIN_FILES: usize = 200;
/// A batch whose new files come to more than this uploads them one by one, as a bundle is built in memory.
const BUNDLE_MAX_BYTES: usize = 1024 * 1024 * 1024;

static VERBOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `--verbose`: print how long hashing, each API call and the uploads take.
pub fn set_verbose(on: bool) {
    VERBOSE.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn verbose() -> bool {
    VERBOSE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Run `f`, and with `--verbose` print how long it took.
pub fn timed<T>(label: impl FnOnce() -> String, f: impl FnOnce() -> T) -> T {
    if !verbose() {
        return f();
    }
    let start = Instant::now();
    let out = f();
    eprintln!("visualci: {} ({} ms)", label(), start.elapsed().as_millis());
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

/// Every snapshot's registration and bytes (`registration`), hashed in parallel, in order.
///
/// # Errors
/// The first snapshot (in order) whose file can't be read or classified.
pub fn registrations(snapshots: &[Snapshot]) -> Result<Vec<(serde_json::Value, Vec<u8>)>> {
    timed(|| format!("hashed {} snapshots", snapshots.len()), || par_map(snapshots, registration))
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

/// The snapshots with every empty file (0 bytes) sent as a failed snapshot under its own name, saying so, so one empty
/// file doesn't refuse the whole upload (a tool that left a 0-byte PDF, sc-10698). Each is noted on stderr.
#[must_use]
pub fn empty_as_failed(snapshots: &[Snapshot]) -> Vec<Snapshot> {
    snapshots
        .iter()
        .map(|s| {
            let empty = s.error.is_none()
                && match &s.content {
                    Some(c) => c.is_empty(),
                    None => std::fs::metadata(&s.path).is_ok_and(|m| m.is_file() && m.len() == 0),
                };
            if !empty {
                return s.clone();
            }
            // Its kind from the file it is (names usually leave the extension out): a framework snapshot's is text
            let (error, kind) = if s.content.is_some() {
                (format!("the snapshot's content is empty (in {})", s.path.display()), "text".to_string())
            } else {
                let path = s.path.to_string_lossy();
                (format!("the file is empty (0 bytes): {path}"), failure_kind(&path, s.kind.as_deref()))
            };
            eprintln!("visualci: {}: {error}; sent as a failed snapshot", s.name);
            Snapshot { error: Some(error), kind: Some(kind), ..s.clone() }
        })
        .collect()
}

/// A failure's kind: the one given, else from the name's extension (`.png` an image, `.json` text), else a document.
#[must_use]
pub fn failure_kind(name: &str, given: Option<&str>) -> String {
    if let Some(kind) = given {
        return kind.to_string();
    }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" => "image",
        "txt" | "json" | "html" | "htm" | "md" | "xml" | "csv" | "yaml" | "yml" => "text",
        _ => "document",
    }
    .to_string()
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
            .context("set VISUALCI_TOKEN (a project token, vci_...), pass --token, or run `visualci login`")?;
        let project = project
            .or_else(|| std::env::var("VISUALCI_PROJECT").ok().filter(|p| !p.is_empty()))
            .or_else(|| crate::config_file::discover().ok().flatten().and_then(|f| f.config.project));
        let http = crate::http::client(Duration::from_secs(300))?;
        Ok(Self { api_url, token, project, http })
    }

    /// A request with the token, and the project for a personal token.
    fn authed(&self, request: reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder {
        let request = request.bearer_auth(&self.token);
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
    /// Cloudflare's 520 to 524 (a deploy restarting the server answers "no healthy upstream", 4 Dec 2026: an upload
    /// stopped after six batches and the build never finished), or a connection that failed or timed out (connecting
    /// gives up after `http::CONNECT_TIMEOUT`). Up to ten tries over about a minute of waits, longer than a deploy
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
                        "visualci: {path}: {} (try {attempt} of {TRIES}), trying again in {:.1} s",
                        response.status(),
                        wait.as_secs_f64()
                    );
                    wait
                }
                Ok(response) => return read(response, path),
                Err(e) if (e.is_timeout() || e.is_connect()) && attempt < TRIES => {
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

    /// Register snapshots and upload the files the server doesn't have. Returns (registered, uploaded files).
    ///
    /// Each distinct file is uploaded once per run, however many snapshots hold it: the server answers an upload URL
    /// for every snapshot whose file it lacks, and identical files share one content-addressed key, which the store
    /// lets one client write only about once a second (sc-9174: 14 identical files written at once were refused with
    /// 429, and the upload failed).
    pub fn add_snapshots(&self, build_id: &str, snapshots: &[Snapshot]) -> Result<(usize, usize)> {
        let snapshots = &empty_as_failed(snapshots);
        // A run of `--runs` keeps them for comparing, and the last run's are sent after (sc-10697)
        if let Some(dir) = crate::stability::capture_dir() {
            crate::stability::capture(&dir, snapshots)?;
            return Ok((snapshots.len(), 0));
        }
        let mut uploaded = 0;
        let mut sent: HashSet<String> = HashSet::new();
        for chunk in snapshots.chunks(BATCH) {
            let (mut params, files): (Vec<_>, Vec<_>) = registrations(chunk)?.into_iter().unzip();
            crate::stability::mark_unstable(&mut params, chunk);
            let response =
                self.post(&format!("/api/v1/builds/{build_id}/snapshots"), &json!({ "snapshots": params }))?;
            let results = response["snapshots"].as_array().cloned().unwrap_or_default();
            let mut uploads: Vec<(String, String, Vec<u8>, String)> = Vec::new();
            for (((r, p), bytes), s) in results.iter().zip(&params).zip(files).zip(chunk) {
                let Some(url) = r["upload_url"].as_str() else { continue };
                if !sent.insert(p["sha256"].as_str().unwrap_or(url).to_string()) {
                    continue;
                }
                let content_type = r["content_type"].as_str().unwrap_or("application/octet-stream").to_string();
                let file = if s.content.is_some() {
                    format!("{} (from {})", s.name, s.path.display())
                } else {
                    s.path.display().to_string()
                };
                uploads.push((url.to_string(), content_type, bytes, file));
            }
            uploaded += uploads.len();
            let upload_bytes: usize = uploads.iter().map(|(_, _, b, _)| b.len()).sum();
            let count = uploads.len();
            if count > BUNDLE_MIN_FILES && upload_bytes <= BUNDLE_MAX_BYTES {
                let files: Vec<&[u8]> = uploads.iter().map(|(_, _, b, _)| b.as_slice()).collect();
                timed(|| format!("uploaded {count} files as one bundle"), || self.send_bundle(build_id, &files))
                    .with_context(|| format!("uploading {count} files as a bundle"))?;
                continue;
            }
            let next = std::sync::atomic::AtomicUsize::new(0);
            timed(
                || format!("uploaded {count} files, {} KB", upload_bytes / 1024),
                || {
                    std::thread::scope(|scope| -> Result<()> {
                        // Each thread takes the next file when it's done with one, so a large PDF holds up no others.
                        let (next, uploads) = (&next, &uploads);
                        let handles: Vec<_> = (0..UPLOADS.min(uploads.len()))
                            .map(|_| {
                                scope.spawn(move || -> Result<()> {
                                    let take = || next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                    while let Some((url, content_type, bytes, file)) = uploads.get(take()) {
                                        self.put_blob(url, content_type, bytes)
                                            .with_context(|| format!("uploading {file}"))?;
                                    }
                                    Ok(())
                                })
                            })
                            .collect();
                        for h in handles {
                            h.join().map_err(|_| anyhow::anyhow!("upload thread panicked"))??;
                        }
                        Ok(())
                    })
                },
            )?;
        }
        Ok((snapshots.len(), uploaded))
    }

    /// Send these files as one bundle (sc-8868): a tar.zst of each file named by its SHA-256, declared with each one's
    /// hash and size, PUT to the one URL the server signs for exactly its size, then completed. The server checks every
    /// file against its hash before storing any, and the build waits for it once finalized.
    fn send_bundle(&self, build_id: &str, files: &[&[u8]]) -> Result<()> {
        let mut writer = visualci_core::bundle::Writer::new(Vec::new())?;
        let mut declared = Vec::with_capacity(files.len());
        for bytes in files {
            let sha256 = visualci_core::sha256_hex(bytes);
            writer.add(&sha256, bytes)?;
            declared.push(json!({ "sha256": sha256, "size": bytes.len() }));
        }
        let bundle = writer.finish()?;
        let answer = self.post(
            &format!("/api/v1/builds/{build_id}/bundles"),
            &json!({ "files": declared, "compressed_size": bundle.len() }),
        )?;
        let (Some(id), Some(url)) = (answer["id"].as_str(), answer["upload_url"].as_str()) else {
            bail!("the server's answer to a bundle has no id or upload_url: {answer}");
        };
        self.put_blob(url, "application/zstd", &bundle).context("uploading the bundle")?;
        self.post(&format!("/api/v1/builds/{build_id}/bundles/{id}/complete"), &json!({}))?;
        Ok(())
    }

    /// Upload one file to its storage URL. The store limits how fast one client may write (R2 answers 429, 3 Dec
    /// 2026: a CI run's upload failed on one), and has bad moments: a 429, a 5xx or a dropped connection is tried
    /// again, up to six times in all, waiting longer each time or as long as `Retry-After` asks (at most 30 s), plus up
    /// to half as long again at random, so parallel uploads refused together don't all try again together.
    /// `--verbose` prints each retry.
    fn put_blob(&self, url: &str, content_type: &str, bytes: &[u8]) -> Result<()> {
        const TRIES: u32 = 6;
        let mut attempt = 1;
        loop {
            let sent = self.http.put(url).header("content-type", content_type).body(bytes.to_vec()).send();
            let wait = match sent {
                Ok(response) if response.status().is_success() => return Ok(()),
                Ok(response) if retryable(response.status()) && attempt < TRIES => {
                    jitter(retry_after(&response).unwrap_or_else(|| backoff(attempt)))
                }
                Ok(response) if retryable(response.status()) => {
                    bail!("the store refused it {TRIES} times, the last with {}", response.status())
                }
                Ok(response) => bail!("the store refused it with {}", response.status()),
                Err(e) if (e.is_timeout() || e.is_connect() || e.is_request()) && attempt < TRIES => {
                    jitter(backoff(attempt))
                }
                Err(e) => return Err(e.into()),
            };
            if verbose() {
                eprintln!(
                    "visualci: upload refused (try {attempt} of {TRIES}), trying again in {:.1} s",
                    wait.as_secs_f64()
                );
            }
            std::thread::sleep(wait);
            attempt += 1;
        }
    }

    /// Wait until the build passes or fails under its CI mode, or until the timeout, and answer it as it is then.
    /// Follows the build's live stream (`GET /api/v1/live/builds/{id}`, server-sent events), which starts with the
    /// build as it is now; polls instead when the server has no stream (an older server), refuses one (its limits), or
    /// a proxy holds it back (no first event within [`WaitTiming::first_event`]).
    pub fn wait(&self, id: &str, timeout: Duration) -> Result<Build> {
        self.wait_with(id, timeout, WaitTiming::default())
    }

    /// Wait until the build is processed (completed or failed), not until it's decided: `publish` reports a change
    /// waiting for review without waiting for the review, whatever the project's `ci_mode`.
    pub fn wait_processed(&self, id: &str, timeout: Duration) -> Result<Build> {
        self.wait_with(id, timeout, WaitTiming { until_processed: true, ..WaitTiming::default() })
    }

    fn wait_with(&self, id: &str, timeout: Duration, timing: WaitTiming) -> Result<Build> {
        let deadline = Instant::now() + timeout;
        // Streams that end without saying anything (the server going away mid-deploy): after three, poll
        let mut silent_ends = 0;
        while Instant::now() < deadline && silent_ends < 3 {
            match self.follow(id, deadline, timing) {
                Followed::Decided(build) => return Ok(*build),
                Followed::Ended { heard } => {
                    silent_ends = if heard { 0 } else { silent_ends + 1 };
                    if verbose() {
                        eprintln!("visualci: the live stream ended; connecting again");
                    }
                    std::thread::sleep(timing.reconnect.min(deadline.saturating_duration_since(Instant::now())));
                }
                Followed::Unavailable(why) => {
                    if verbose() {
                        eprintln!("visualci: no live updates ({why}); polling");
                    }
                    break;
                }
            }
        }
        // Polling, and a last read at the deadline
        loop {
            let build = self.build(id)?;
            let now = Instant::now();
            if timing.done(&build) || now >= deadline {
                return Ok(build);
            }
            std::thread::sleep(timing.poll_every.min(deadline - now));
        }
    }

    /// Follow the build's live stream until it's decided, the stream ends or stalls, or the deadline.
    fn follow(&self, id: &str, deadline: Instant, timing: WaitTiming) -> Followed {
        let path = format!("/api/v1/live/builds/{id}");
        let request = self
            .authed(self.http.get(format!("{}{path}", self.api_url)))
            .header("accept", "text/event-stream")
            .timeout(deadline.saturating_duration_since(Instant::now()) + Duration::from_secs(5));
        let events = live_events(request);
        let opened = Instant::now();
        let mut heard_from = opened;
        let mut heard = false;
        let mut read_at = opened;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Followed::Ended { heard };
            }
            // A stream that only sends comments may have stopped hearing about changes (the server's listener lost
            // its connection): read the build now and then too
            if heard && now >= read_at + timing.backstop {
                read_at = now;
                if let Ok(build) = self.build(id)
                    && timing.done(&build)
                {
                    return Followed::Decided(Box::new(build));
                }
            }
            // Before the first event: a proxy holding the stream back. After it: a stalled connection (the server
            // sends a comment every 15 seconds).
            let limit = if heard {
                (heard_from + timing.silence).min(read_at + timing.backstop)
            } else {
                opened + timing.first_event
            };
            match events.recv_timeout(limit.min(deadline).saturating_duration_since(now)) {
                Ok(LiveMessage::Refused(why)) => return Followed::Unavailable(why),
                Ok(LiveMessage::Comment) => heard_from = Instant::now(),
                Ok(LiveMessage::Event { name, data }) => {
                    heard_from = Instant::now();
                    if name != "snapshot" && name != "build" {
                        continue;
                    }
                    match serde_json::from_str::<Build>(&data) {
                        Ok(build) if timing.done(&build) => return Followed::Decided(Box::new(build)),
                        Ok(_) => heard = true,
                        Err(e) => return Followed::Unavailable(format!("an event it couldn't read: {e}")),
                    }
                }
                Ok(LiveMessage::End) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Followed::Ended { heard };
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                    return Followed::Ended { heard };
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if heard => {
                    if Instant::now() >= heard_from + timing.silence {
                        return Followed::Ended { heard };
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    return Followed::Unavailable(format!(
                        "nothing within {} s: a proxy may be holding the stream back",
                        timing.first_event.as_secs()
                    ));
                }
            }
        }
    }
}

/// How `wait` follows a build.
#[derive(Clone, Copy, Debug)]
struct WaitTiming {
    /// How long a new stream may take to send its first event before `wait` polls instead.
    first_event: Duration,
    /// How long an open stream may stay silent (it sends a comment every 15 s) before `wait` connects again.
    silence: Duration,
    /// How long `wait` waits before connecting again after a stream ended.
    reconnect: Duration,
    /// How often `wait` also reads the build while it follows the stream, in case the stream stopped hearing.
    backstop: Duration,
    /// How often `wait` reads the build when it polls.
    poll_every: Duration,
    /// Stop once the build is processed (completed or failed) instead of once it's decided.
    until_processed: bool,
}

impl WaitTiming {
    /// Whether `wait` is done with this build.
    fn done(&self, build: &Build) -> bool {
        if self.until_processed {
            matches!(build.state.as_str(), "completed" | "failed")
        } else {
            build.passed.is_some()
        }
    }
}

impl Default for WaitTiming {
    fn default() -> Self {
        Self {
            first_event: Duration::from_secs(10),
            silence: Duration::from_secs(45),
            reconnect: Duration::from_secs(1),
            backstop: Duration::from_secs(60),
            poll_every: Duration::from_secs(2),
            until_processed: false,
        }
    }
}

/// How following a stream went.
enum Followed {
    /// The build passed or failed.
    Decided(Box<Build>),
    /// The stream ended or stalled; `heard` when it sent the build first.
    Ended { heard: bool },
    /// No stream to follow: poll instead.
    Unavailable(String),
}

/// What the thread reading a live stream passes on.
enum LiveMessage {
    /// The server answered something other than an event stream.
    Refused(String),
    Event {
        name: String,
        data: String,
    },
    /// A keep-alive comment.
    Comment,
    End,
}

/// Send `request` and read its server-sent events on a thread of their own, so the caller can give up on a stream that
/// says nothing. The thread ends with the stream, or at its next line once the receiver is gone.
fn live_events(request: reqwest::blocking::RequestBuilder) -> std::sync::mpsc::Receiver<LiveMessage> {
    use std::io::BufRead;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let response = match request.send() {
            Ok(response) => response,
            Err(e) => {
                let _ = tx.send(LiveMessage::Refused(e.to_string()));
                return;
            }
        };
        let status = response.status();
        let content_type =
            response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
        if !status.is_success() || !content_type.starts_with("text/event-stream") {
            let _ = tx.send(LiveMessage::Refused(format!("HTTP {status}, {content_type}")));
            return;
        }
        let (mut name, mut data) = (String::new(), Vec::<String>::new());
        for line in std::io::BufReader::new(response).lines() {
            let Ok(line) = line else { break };
            let message = if line.is_empty() {
                if data.is_empty() {
                    name.clear();
                    continue;
                }
                let event = if name.is_empty() { "message".to_string() } else { std::mem::take(&mut name) };
                LiveMessage::Event { name: event, data: std::mem::take(&mut data).join("\n") }
            } else if line.starts_with(':') {
                LiveMessage::Comment
            } else {
                let (field, value) = line.split_once(':').unwrap_or((line.as_str(), ""));
                let value = value.strip_prefix(' ').unwrap_or(value);
                match field {
                    "event" => name = value.to_string(),
                    "data" => data.push(value.to_string()),
                    _ => {}
                }
                continue;
            };
            if tx.send(message).is_err() {
                return;
            }
        }
        let _ = tx.send(LiveMessage::End);
    });
    rx
}

fn read(response: reqwest::blocking::Response, path: &str) -> Result<serde_json::Value> {
    let status = response.status();
    let text = response.text()?;
    if !status.is_success() {
        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v["description"].as_str().or(v["error"].as_str()).map(str::to_string))
            .unwrap_or(text);
        bail!("{path}: HTTP {status}: {message}");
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

/// A snapshot's registration (as `POST /builds/:id/snapshots` takes it) and its bytes.
///
/// # Errors
/// When the file can't be read or classified.
pub fn registration(s: &Snapshot) -> Result<(serde_json::Value, Vec<u8>)> {
    if let Some(error) = &s.error {
        let kind = failure_kind(&s.name, s.kind.as_deref());
        return Ok((json!({ "name": s.name, "platform": s.platform, "kind": kind, "error": error }), Vec::new()));
    }
    let bytes = match &s.content {
        Some(c) => c.clone(),
        None => std::fs::read(&s.path).with_context(|| format!("reading {}", s.path.display()))?,
    };
    let (kind, fingerprint, mut content_type) = if s.content.is_some() {
        ("text", Some(visualci_core::sha256_hex(&bytes)), "text/plain")
    } else {
        classify(&s.path, &bytes)?
    };
    if kind == "text" {
        let name = s.path.file_name().and_then(|n| n.to_str());
        content_type =
            Format::detect(s.format.as_deref(), None, if s.content.is_some() { None } else { name }).content_type();
    }
    let mut params = json!({
        "name": s.name,
        "platform": s.platform,
        "kind": kind,
        "sha256": visualci_core::sha256_hex(&bytes),
        "size": bytes.len(),
        "content_type": content_type,
        "threshold": s.threshold,
        "engine": s.engine,
        "format": s.format,
        "ignore": s.ignore,
    });
    if let Some(meta) = &s.meta {
        params["meta"] = meta.clone();
    }
    // An image goes by its file's hash alone: the server fingerprints the files it doesn't have (sc-8999).
    if let Some(fingerprint) = fingerprint {
        params["fingerprint"] = json!(fingerprint);
    }
    Ok((params, bytes))
}

/// A registration as a manifest entry, normalized as the server stores the snapshot (`models::build_groups::entry_of`):
/// a text snapshot's format as the server detects it, the ignore rules as their full JSON.
///
/// # Errors
/// When the ignore rules aren't valid.
pub fn entry_of(params: &serde_json::Value) -> Result<visualci_core::manifest::Entry> {
    let str_of = |k: &str| params[k].as_str().map(str::to_string);
    let kind = str_of("kind").unwrap_or_default();
    let name = str_of("name").unwrap_or_default();
    let format = (kind == "text").then(|| {
        Format::detect(params["format"].as_str(), params["content_type"].as_str(), Some(&name)).as_str().to_string()
    });
    let ignore: visualci_core::snapshot_text::IgnoreRules = if params["ignore"].is_null() {
        visualci_core::snapshot_text::IgnoreRules::default()
    } else {
        serde_json::from_value(params["ignore"].clone()).context("reading a snapshot's ignore rules")?
    };
    Ok(visualci_core::manifest::Entry {
        name,
        platform: str_of("platform").unwrap_or_default(),
        kind,
        // An image's entry holds its file's hash, as `check_groups` tells the server (`image_hash`).
        fingerprint: str_of("fingerprint").or_else(|| str_of("sha256")).unwrap_or_default(),
        format,
        engine: str_of("engine"),
        threshold: params["threshold"].as_f64(),
        ignore_anti_aliasing: params["ignore_anti_aliasing"].as_bool(),
        ignore: serde_json::to_value(ignore)?,
    })
}

/// Kind, fingerprint and content type of a file. An image has no fingerprint here: it isn't decoded, and the server
/// fingerprints the images it hasn't seen (sc-8999). A PDF keeps its fingerprint, since its bytes change from run to
/// run (dates, IDs) while what it draws doesn't, and the fingerprint saves the upload and the render.
pub fn classify(path: &Path, bytes: &[u8]) -> Result<(&'static str, Option<String>, &'static str)> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if bytes.starts_with(b"%PDF") {
        return Ok(("document", Some(visualci_core::pdf::fingerprint_bytes(bytes).document), "application/pdf"));
    }
    let image_type = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    };
    if let Some(content_type) = image_type {
        return Ok(("image", None, content_type));
    }
    let name = path.file_name().and_then(|n| n.to_str());
    Ok(("text", Some(visualci_core::sha256_hex(bytes)), Format::detect(None, None, name).content_type()))
}

/// One snapshot split out of a snapshot file: its name, format, content and the file it came from.
pub struct FrameworkSnapshot {
    pub name: String,
    pub format: Format,
    pub content: Vec<u8>,
    pub file: PathBuf,
}

/// Snapshots from test frameworks' snapshot files under the given paths (`.snap`, `.ambr`), one per test. With
/// `framework`, every file is read as that framework's; otherwise each file's own is detected.
pub fn collect_framework_snapshots(
    paths: &[PathBuf],
    framework: Option<Framework>,
    prefix: &str,
) -> Result<Vec<FrameworkSnapshot>> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.is_dir() {
                if !matches!(name, "node_modules" | "target" | ".git") {
                    walk(&p, out)?;
                }
            } else if name.ends_with(".snap") || name.ends_with(".ambr") {
                out.push(p);
            }
        }
        Ok(())
    }
    let prefix = &prefix.replace('\\', "/");
    let mut out = Vec::new();
    for root in paths {
        let files = if root.is_dir() {
            let mut f = Vec::new();
            walk(root, &mut f)?;
            f
        } else {
            vec![root.clone()]
        };
        for file in files {
            let content = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
            let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let Some(fw) = framework.or_else(|| Framework::detect(file_name, &content)) else { continue };
            let entries = adapters::parse(fw, &content).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?;
            let relative = if root.is_dir() { file.strip_prefix(root).unwrap_or(&file) } else { Path::new(file_name) };
            let relative = relative.to_string_lossy();
            for e in entries {
                let name = format!("{prefix}{}", adapters::snapshot_name(&relative, &e.name));
                out.push(FrameworkSnapshot {
                    name,
                    format: e.format,
                    content: e.content.into_bytes(),
                    file: file.clone(),
                });
            }
        }
    }
    Ok(out)
}

/// Whether this runs in CI (a detected provider, or `CI=true`).
pub fn running_in_ci() -> bool {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let provider = crate::ci::detect(&env, &|_| None).provider;
    crate::ci::in_ci(&env, provider)
}

/// Commit, branch, pull request number and ancestor commits, from CI variables or git.
/// The commit, branch, pull request and environment of this run, from the CI provider or git. `environment` overrides
/// the detected one (`publish --environment`); a run outside CI still records its user and machine.
pub fn git_context(environment: Option<&str>) -> serde_json::Value {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
    };
    let ci = crate::ci::detect(&env, &|path| std::fs::read_to_string(path).ok());
    let commit = ci.commit.or_else(|| git(&["rev-parse", "HEAD"])).unwrap_or_else(|| "unknown".to_string());
    let branch =
        ci.branch.or_else(|| git(&["rev-parse", "--abbrev-ref", "HEAD"])).unwrap_or_else(|| "unknown".to_string());
    let pr_number = ci.pr_number;
    let base_branch = ci.base_branch;
    let in_ci = crate::ci::in_ci(&env, ci.provider);
    let environment =
        environment.map_or_else(|| crate::ci::environment(&env, ci.provider, std::env::consts::OS), str::to_string);
    let environment_info = if in_ci {
        json!({
            "provider": ci.provider,
            "job_url": crate::ci::job_url(&env, ci.provider),
            "repository_url": crate::ci::repository_url(&env, ci.provider),
        })
    } else {
        let machine = env("HOSTNAME")
            .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|h| h.trim().to_string()))
            .or_else(|| {
                Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            })
            .filter(|h| !h.is_empty());
        let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some();
        json!({ "user": env("USER").or_else(|| env("USERNAME")), "machine": machine, "dirty": dirty })
    };
    let parents = crate::ancestors::of_build(&commit, git);
    let mut context = json!({
        "commit": commit, "branch": branch, "pr_number": pr_number, "base_branch": base_branch, "parent_commits": parents,
        "environment": environment, "environment_info": environment_info,
    });
    // A shallow clone's history stops at its edge: the server then can't tell a rebase from a build past it. In
    // `environment_info`, which servers store as it comes, so a server from before the field still takes the build.
    if crate::ancestors::shallow(git) {
        context["environment_info"]["shallow"] = json!(true);
    }
    context
}

/// Files to send, as (snapshot name, path), and files left out, as (path, why).
pub type Collected = (Vec<(String, PathBuf)>, Vec<(PathBuf, String)>);

/// Files under the given paths, with snapshot names from their paths (relative to a directory argument, without the
/// extension), and the files in directories that were left out, with why. PDFs, PNG, JPEG and WebP images are sent as
/// themselves; any other file that's text (Markdown, YAML, XML, CSV, SVG, source code...) as a text snapshot. Binary
/// files of other types and hidden files are skipped. A file named on the command line is always sent.
/// A relative path as a snapshot name: its parts joined with `/` on every OS, so a Windows runner names a file in a
/// folder as Linux and macOS do (`charts/bar`, not `charts\bar`), and their builds compare with the same baselines.
fn slash_path(path: &Path) -> String {
    path.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

pub fn collect(paths: &[PathBuf], prefix: &str, keep_extension: bool) -> Result<Collected> {
    fn walk(
        dir: &Path,
        root: &Path,
        out: &mut Vec<(String, PathBuf)>,
        skipped: &mut Vec<(PathBuf, String)>,
        prefix: &str,
        keep_extension: bool,
    ) -> Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(&p, root, out, skipped, prefix, keep_extension)?;
            } else if let Some(reason) = skip_reason(&p) {
                skipped.push((p, reason));
            } else {
                let rel = p.strip_prefix(root).unwrap_or(&p);
                let rel = if keep_extension { rel.to_path_buf() } else { rel.with_extension("") };
                out.push((format!("{prefix}{}", slash_path(&rel)), p));
            }
        }
        Ok(())
    }
    // A prefix written with Windows's separator (`--prefix app\`) is a folder too
    let prefix = &prefix.replace('\\', "/");
    let (mut out, mut skipped) = (Vec::new(), Vec::new());
    for path in paths {
        if path.is_dir() {
            walk(path, path, &mut out, &mut skipped, prefix, keep_extension)?;
        } else {
            let name = if keep_extension { path.file_name() } else { path.file_stem() };
            let name = name.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            out.push((format!("{prefix}{name}"), path.clone()));
        }
    }
    Ok((out, skipped))
}

/// Refuse a set of snapshots where two files would be the same snapshot (the same name and platform), before anything
/// is uploaded: names drop the extension, so `welcome.html` and `welcome.txt` are both `welcome`.
///
/// # Errors
/// Names every clash, with both files.
pub fn check_unique(snapshots: &[Snapshot]) -> Result<()> {
    let mut seen: std::collections::HashMap<(&str, &str), &Path> = std::collections::HashMap::new();
    let mut clashes = Vec::new();
    for s in snapshots {
        if let Some(first) = seen.insert((s.name.as_str(), s.platform.as_str()), &s.path)
            && first != s.path
        {
            clashes.push(format!("  {}: {} and {}", s.name, first.display(), s.path.display()));
        }
    }
    if clashes.is_empty() {
        return Ok(());
    }
    bail!(
        "{} {} would be the same snapshot, so nothing was uploaded:\n{}\nNames drop the file's extension. Pass \
         --keep-extension (or `keep_extension: true` on the visualci.yml upload) to keep it in the name, or upload \
         them with different --prefix values. A backslash in a name counts as / (`a\\b` and `a/b` are one name).",
        clashes.len(),
        if clashes.len() == 1 { "pair of files" } else { "pairs of files" },
        clashes.join("\n")
    )
}

/// Why a file in a directory isn't sent, or `None` when it is.
fn skip_reason(p: &Path) -> Option<String> {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.starts_with('.') {
        return Some("hidden file".into());
    }
    let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    if matches!(ext.as_deref(), Some("pdf" | "png" | "jpg" | "jpeg" | "webp")) {
        return None;
    }
    let mut head = vec![0u8; 8192];
    let n = std::fs::File::open(p).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).ok()?;
    looks_binary(&head[..n]).then(|| "binary file: not a PDF, a PNG, JPEG or WebP image, or text".to_string())
}

/// Whether the start of a file is binary: a NUL byte, or bytes that aren't UTF-8 (a character cut off at the end of
/// the sample doesn't count).
fn looks_binary(head: &[u8]) -> bool {
    head.contains(&0) || std::str::from_utf8(head).is_err_and(|e| e.error_len().is_some())
}

/// A storage write worth trying again: too many requests, or the store's own trouble.
fn retryable(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

/// An API answer worth trying again: too many requests, or a gateway that couldn't reach the server, Cloudflare's
/// 520 to 524 included (a 522 after 40 s failed a `build create`, 7 Dec 2026). With a 524 the request may have run:
/// every API call is safe to repeat. A 500 is the server's own error: trying again won't help.
fn gateway_retryable(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 502 | 503 | 504 | 520..=524)
}

/// How long `Retry-After` (in seconds) asks to wait, at most 30 s.
fn retry_after(response: &reqwest::blocking::Response) -> Option<Duration> {
    let seconds: u64 = response.headers().get(reqwest::header::RETRY_AFTER)?.to_str().ok()?.trim().parse().ok()?;
    Some(Duration::from_secs(seconds.min(30)))
}

/// 0.5 s, 1 s, 2 s, 4 s, then 8 s between tries.
fn backoff(attempt: u32) -> Duration {
    Duration::from_millis(500 * 2u64.pow((attempt - 1).min(4)))
}

/// `wait` and up to half as long again, at random.
fn jitter(wait: Duration) -> Duration {
    use std::hash::{BuildHasher, Hasher};
    let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
    wait + wait.mul_f64((random % 1000) as f64 / 2000.0)
}

#[cfg(test)]
#[path = "client_test.rs"]
mod tests;
