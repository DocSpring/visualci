//! VisualCI's renderer. Runs in a sandbox (gVisor, no service-account token, egress only to the API and object
//! storage) and never sees the database: it claims a render from the API, downloads the PDF from a presigned URL,
//! rasterizes it, extracts each page's text, fingerprints each page, uploads the PNGs to presigned URLs and reports
//! the pages back.
//!
//! Configuration (environment):
//! - `VISUALCI_API_URL`: the app's URL, e.g. `http://visualci-web:5150`.
//! - `VISUALCI_RENDERER_TOKEN`: the shared renderer token.
//! - `VISUALCI_RENDERER_VERSION`: this image's version (part of every render cache key).
//! - `PDFBOX_CMD`: how to run VisualCI's PDFBox rasterizer, which takes `pdfbox render`'s options (default
//!   `pdfbox-render`, a wrapper script in the image around docker/renderer/VisualciRender.java).
//! - `VISUALCI_HEARTBEAT_FILE`: touched after every poll, and every few seconds while a render is in hand (bounded by
//!   its timeouts), for the container's liveness probe.
//! - `VISUALCI_ONCE`: process at most one render, then exit (tests).
//!
//! `visualci-renderer draw <pdf> [--engine pdfbox|mutool] [--dpi N] [--layout]` draws a local PDF the way a render would, with no
//! API, and prints what the render would report (its pages' sizes, warnings, or its error and whether it's permanent)
//! as JSON. CI runs it on the image against `tests/fixtures` (scripts/ci/renderer-fixtures.sh).
//!
//! A failure is permanent when another attempt would meet it again: the PDF itself can't be read or drawn (PDFBox's
//! parse errors, MuPDF's errors, no page that draws, a PDF over the size limit or the pixel budget). The server doesn't
//! draw such a render again, so one malformed PDF isn't three failures. Timeouts, running out of memory or disk, an
//! engine that exits cleanly with no pages, an unknown engine, a killed engine and storage or API errors are
//! transient, and the next build that needs the PDF draws it again (sc-10019).

mod budget;
mod encrypted;
mod layout;
mod text;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::encrypted::{Encrypted, failure_is_encrypted};

const IDLE_POLL: Duration = Duration::from_secs(2);
const ERROR_BACKOFF: Duration = Duration::from_secs(10);
/// A render taking longer than this is killed and reported as failed.
const RENDER_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_PDF_BYTES: usize = 200 * 1024 * 1024;
/// How often the heartbeat file is touched while a render is in hand. The liveness probe restarts a renderer whose
/// heartbeat is a minute old: touched only between polls, a render and its report taking over ~100 s had the pod
/// restarted mid-report (5 Dec 2026, render 798: 144 pages, SIGTERM while reporting, "stopped", exit 0).
const WORKING_HEARTBEAT: Duration = Duration::from_secs(10);
/// A render's uploads, page images and report are sent again on a connection error, a timeout or a 5xx (or 429), with a
/// doubling wait, until this long after the claim at most: the server's claim timeout is 600 s, after which the render
/// goes to another renderer and this claim's token stops working. Each try's own timeout is cut to the time left.
const CLAIM_BUDGET: Duration = Duration::from_secs(540);
/// After SIGTERM, a render's calls stop being tried again this long on: the pod's termination grace period is 330 s.
const SHUTDOWN_BUDGET: Duration = Duration::from_secs(320);
/// The most one try of an API call (a render's uploads, its report) may take: the server answers in well under a second.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(35);
/// The most one page image's upload to the blob store may take.
const PUT_TIMEOUT: Duration = Duration::from_secs(120);
const RETRY_FIRST_WAIT: Duration = Duration::from_secs(1);
const RETRY_MAX_WAIT: Duration = Duration::from_secs(30);

/// When SIGTERM arrived, if it has: a render's calls stop being tried again [`SHUTDOWN_BUDGET`] after.
static STOPPING_AT: std::sync::OnceLock<tokio::time::Instant> = std::sync::OnceLock::new();

/// `deadline`, or sooner once the renderer is stopping.
fn effective(deadline: tokio::time::Instant) -> tokio::time::Instant {
    STOPPING_AT.get().map_or(deadline, |at| deadline.min(*at + SHUTDOWN_BUDGET))
}

/// Try `attempt` until it succeeds, fails for good, or `deadline` ([`effective`]) comes, waiting longer each time. Each
/// try gets its own timeout: the time left, at most `cap`.
async fn retrying<T, F, Fut>(what: &str, deadline: tokio::time::Instant, cap: Duration, mut attempt: F) -> Result<T>
where
    F: FnMut(Duration) -> Fut,
    Fut: std::future::Future<Output = Result<T, Failed>>,
{
    let mut wait = RETRY_FIRST_WAIT;
    loop {
        let left = effective(deadline).saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            bail!("{what}: out of time for this claim");
        }
        match attempt(left.min(cap)).await {
            Ok(v) => return Ok(v),
            Err(Failed { error, transient: true }) if tokio::time::Instant::now() + wait < effective(deadline) => {
                eprintln!("{error:#}; trying again in {}s", wait.as_secs_f32());
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(RETRY_MAX_WAIT);
            }
            Err(f) => return Err(f.error),
        }
    }
}

/// A failure another attempt would meet again: the PDF itself can't be read or drawn. Reported with
/// `"permanent": true`, so the server doesn't draw it again.
#[derive(Debug)]
struct Permanent(String);

impl std::fmt::Display for Permanent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Permanent {}

fn permanent(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Permanent(message.into()))
}

fn is_permanent(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Permanent>())
}

/// What the renderer says when a render fails: its error, and whether it's [`Permanent`].
fn failure_body(e: &anyhow::Error) -> serde_json::Value {
    let mut body = serde_json::json!({ "error": format!("{e:#}") });
    if is_permanent(e) {
        body["permanent"] = serde_json::json!(true);
    }
    body
}

/// A drawn PDF: its pages, the PNGs to upload (by SHA-256), the document's fingerprint and the engine's warnings.
/// `encrypted` when the engine couldn't open it without a password: no pages, and a warning saying so (sc-10424).
struct Drawn {
    pages: Vec<Page>,
    files: Vec<(String, Vec<u8>)>,
    document_fingerprint: String,
    warnings: Vec<String>,
    encrypted: bool,
    /// An encrypted PDF's structure, when its fingerprint is made of it.
    structure: Option<visualci_core::pdf::Structure>,
}

#[derive(Clone)]
struct Config {
    api_url: String,
    token: String,
    version: String,
    pdfbox_cmd: Vec<String>,
    heartbeat_file: Option<PathBuf>,
    once: bool,
}

impl Config {
    fn from_env() -> Result<Self> {
        let var = |name: &str| std::env::var(name).with_context(|| format!("{name} isn't set"));
        Ok(Self {
            api_url: var("VISUALCI_API_URL")?.trim_end_matches('/').to_string(),
            token: var("VISUALCI_RENDERER_TOKEN")?,
            version: var("VISUALCI_RENDERER_VERSION")?,
            pdfbox_cmd: std::env::var("PDFBOX_CMD")
                .unwrap_or_else(|_| "pdfbox-render".to_string())
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            heartbeat_file: std::env::var("VISUALCI_HEARTBEAT_FILE").ok().map(PathBuf::from),
            once: std::env::var("VISUALCI_ONCE").is_ok(),
        })
    }
}

#[derive(Debug, Deserialize)]
struct Job {
    id: i64,
    engine: String,
    dpi: u32,
    source_url: String,
    source_sha256: String,
    /// This claim's token: the server takes this render's uploads and completion only with it.
    token: String,
    /// Also read each page's text with its position ([`layout`]).
    #[serde(default)]
    text_layout: bool,
}

#[derive(Debug, Serialize)]
struct Page {
    image: String,
    image_fingerprint: String,
    fingerprint: String,
    width: u32,
    height: u32,
    text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    layout: String,
}

struct Api {
    config: Config,
    http: reqwest::Client,
    /// How long after its claim a render's calls are tried again ([`CLAIM_BUDGET`]; shorter in tests).
    claim_budget: Duration,
    /// How often the heartbeat is touched while a render is in hand ([`WORKING_HEARTBEAT`]; shorter in tests).
    heartbeat_every: Duration,
}

/// Why a request didn't succeed, and whether it's worth sending again.
#[derive(Debug)]
struct Failed {
    error: anyhow::Error,
    /// A connection error, a timeout, a 5xx or a 429: the server may take it next time. A 4xx says it never will.
    transient: bool,
}

impl Api {
    fn new(config: Config) -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?,
            config,
            claim_budget: CLAIM_BUDGET,
            heartbeat_every: WORKING_HEARTBEAT,
        })
    }

    /// POST once, without a render's token: the claim. A failed claim is tried again by the main loop.
    async fn post<T: serde::de::DeserializeOwned>(&self, path: &str, body: &serde_json::Value) -> Result<T> {
        self.post_once(path, body, None, ATTEMPT_TIMEOUT).await.map_err(|f| f.error)
    }

    /// POST for a claimed render, with its claim token (`X-Render-Token`) as well as the renderer token, sent again on a
    /// transient failure ([`Failed::transient`]) until `deadline` ([`retrying`]). The server takes a report sent again
    /// after one that went through (its answer lost) and changes nothing.
    async fn post_as<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &serde_json::Value,
        render_token: &str,
        deadline: tokio::time::Instant,
    ) -> Result<T> {
        retrying(&format!("POST {path}"), deadline, ATTEMPT_TIMEOUT, |timeout| {
            self.post_once(path, body, Some(render_token), timeout)
        })
        .await
    }

    async fn post_once<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &serde_json::Value,
        render_token: Option<&str>,
        timeout: Duration,
    ) -> Result<T, Failed> {
        let mut request = self
            .http
            .post(format!("{}{path}", self.config.api_url))
            .timeout(timeout)
            .bearer_auth(&self.config.token)
            .json(body);
        if let Some(t) = render_token {
            request = request.header("x-render-token", t);
        }
        let response = request
            .send()
            .await
            .map_err(|e| Failed { error: anyhow!(e).context(format!("POST {path}")), transient: true })?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(Failed { error: anyhow!("POST {path}: HTTP {status}: {text}"), transient: transient(status) });
        }
        // A body cut off mid-way is a connection error too.
        let bytes = response
            .bytes()
            .await
            .map_err(|e| Failed { error: anyhow!(e).context(format!("POST {path}")), transient: true })?;
        serde_json::from_slice(&bytes).map_err(|e| Failed {
            error: anyhow!(e).context(format!("POST {path}: reading the answer")),
            transient: false,
        })
    }

    /// Upload a page image to its presigned URL, sent again on a transient failure until `deadline` ([`retrying`]).
    async fn put_page(&self, sha: &str, url: &str, png: &[u8], deadline: tokio::time::Instant) -> Result<()> {
        retrying(&format!("uploading page image {sha}"), deadline, PUT_TIMEOUT, |timeout| async move {
            let response = self
                .http
                .put(url)
                .timeout(timeout)
                .header("content-type", "image/png")
                .body(png.to_vec())
                .send()
                .await
                .map_err(|e| Failed {
                    error: anyhow!(e).context(format!("uploading page image {sha}")),
                    transient: true,
                })?;
            let status = response.status();
            if status.is_success() {
                Ok(())
            } else {
                Err(Failed {
                    error: anyhow!("uploading page image {sha}: HTTP {status}"),
                    transient: transient(status),
                })
            }
        })
        .await
    }

    async fn claim(&self) -> Result<Option<Job>> {
        #[derive(Deserialize)]
        struct Claimed {
            job: Option<Job>,
        }
        let claimed: Claimed = self
            .post(
                "/internal/renderer/claim",
                &serde_json::json!({ "renderer_version": self.config.version, "text_layout": true }),
            )
            .await?;
        Ok(claimed.job)
    }

    async fn complete(&self, job: &Job, body: serde_json::Value, deadline: tokio::time::Instant) -> Result<()> {
        let path = format!("/internal/renderer/renders/{}/complete", job.id);
        let _: serde_json::Value = self.post_as(&path, &body, &job.token, deadline).await?;
        Ok(())
    }
}

/// Whether a refusal may pass: a 5xx or a 429. Any other 4xx says the server never will take it.
fn transient(status: reqwest::StatusCode) -> bool {
    status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS
}

/// Touch the heartbeat file.
async fn beat(config: &Config) {
    if let Some(path) = &config.heartbeat_file {
        let _ = tokio::fs::write(path, chrono_now()).await;
    }
}

/// Draw a claimed job and report it, touching the heartbeat every [`WORKING_HEARTBEAT`] meanwhile: the render is bounded
/// by [`RENDER_TIMEOUT`] and every call by the claim's deadline ([`CLAIM_BUDGET`]), so a renderer stuck past them still
/// stops beating, and it never acts on a render after the server could have handed it to another renderer. A report
/// that fails after its retries is logged, and the renderer goes on to the next claim: the server's sweep queues the
/// render again once its claim expires.
async fn process(api: &Api, job: &Job) {
    let deadline = tokio::time::Instant::now() + api.claim_budget;
    let work = async {
        let id = job.id;
        eprintln!("render {id}: {} at {} dpi", job.engine, job.dpi);
        let result = tokio::time::timeout(RENDER_TIMEOUT, render(api, job, deadline)).await;
        let body = match result {
            Ok(Ok(drawn)) => {
                eprintln!("render {id}: {} pages", drawn.pages.len());
                let mut body =
                    serde_json::json!({ "pages": drawn.pages, "document_fingerprint": drawn.document_fingerprint });
                if !drawn.warnings.is_empty() {
                    body["warnings"] = serde_json::json!(drawn.warnings);
                }
                if drawn.encrypted {
                    body["encrypted"] = serde_json::json!(true);
                    body["structure"] = serde_json::json!(drawn.structure);
                }
                body
            }
            Ok(Err(e)) => {
                eprintln!("render {id} failed{}: {e:#}", if is_permanent(&e) { " (permanent)" } else { "" });
                failure_body(&e)
            }
            Err(_) => serde_json::json!({ "error": format!("timed out after {}s", RENDER_TIMEOUT.as_secs()) }),
        };
        match api.complete(job, body, deadline).await {
            Ok(()) => eprintln!("render {id}: reported"),
            Err(e) => eprintln!("render {id}: reporting failed: {e:#}"),
        }
    };
    let beating = async {
        loop {
            beat(&api.config).await;
            tokio::time::sleep(api.heartbeat_every).await;
        }
    };
    tokio::select! { () = work => {}, () = beating => {} }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("draw") {
        return draw_local(&args[1..]).await;
    }
    let config = Config::from_env()?;
    let api = Api::new(config.clone())?;
    eprintln!("visualci-renderer {} polling {}", config.version, config.api_url);

    // On SIGTERM (a rollout) or SIGINT, finish the render in hand, report it, and exit 0; an idle renderer exits at
    // once. The pod's termination grace period (330 s) covers RENDER_TIMEOUT, and retries stop SHUTDOWN_BUDGET after the
    // signal. Nothing else stops the loop: a failed claim
    // or report is logged and the renderer carries on.
    let stop = std::sync::Arc::new(tokio::sync::Notify::new());
    let stopping = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let (stop, stopping) = (stop.clone(), stopping.clone());
        tokio::spawn(async move {
            use tokio::signal::unix::{SignalKind, signal};
            let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else {
                return;
            };
            tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            eprintln!("stopping: finishing the current render, if any");
            let _ = STOPPING_AT.set(tokio::time::Instant::now());
            stopping.store(true, std::sync::atomic::Ordering::SeqCst);
            stop.notify_waiters();
        });
    }
    let idle = |d: Duration| {
        let stop = stop.clone();
        async move {
            tokio::select! { _ = tokio::time::sleep(d) => {}, _ = stop.notified() => {} }
        }
    };

    loop {
        if stopping.load(std::sync::atomic::Ordering::SeqCst) {
            eprintln!("stopped");
            return Ok(());
        }
        beat(&config).await;
        match api.claim().await {
            Ok(Some(job)) => {
                process(&api, &job).await;
                if config.once {
                    return Ok(());
                }
            }
            Ok(None) => {
                if config.once {
                    return Ok(());
                }
                idle(IDLE_POLL).await;
            }
            Err(e) => {
                eprintln!("claim failed: {e:#}");
                idle(ERROR_BACKOFF).await;
            }
        }
    }
}

fn chrono_now() -> String {
    format!("{:?}", std::time::SystemTime::now())
}

/// Draw the job's PDF: its pages, and the document's fingerprint as the CLI computes it (the server keeps it on the
/// PDF's blob, so a later run can send the file's hash alone).
async fn render(api: &Api, job: &Job, deadline: tokio::time::Instant) -> Result<Drawn> {
    let dir = tempfile::tempdir()?;
    // Read in chunks and stop at the limit, rather than take whatever the bucket sends into memory first.
    let mut response = api.http.get(&job.source_url).send().await?.error_for_status()?;
    if response.content_length().is_some_and(|n| n > MAX_PDF_BYTES as u64) {
        return Err(permanent(format!("the PDF is larger than {MAX_PDF_BYTES} bytes")));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > MAX_PDF_BYTES {
            return Err(permanent(format!("the PDF is larger than {MAX_PDF_BYTES} bytes")));
        }
        bytes.extend_from_slice(&chunk);
    }
    let sha = visualci_core::sha256_hex(&bytes);
    if sha != job.source_sha256 {
        bail!("downloaded PDF has SHA-256 {sha}, expected {}", job.source_sha256);
    }
    let drawn = draw(&api.config, &job.engine, job.dpi, job.text_layout, &bytes, dir.path()).await?;
    upload(api, job, &drawn.files, deadline).await?;
    Ok(drawn)
}

/// Draw a PDF's pages in `dir`, with each page's text and fingerprints (and layout, when `text_layout`).
async fn draw(config: &Config, engine: &str, dpi: u32, text_layout: bool, bytes: &[u8], dir: &Path) -> Result<Drawn> {
    let pdf_path = dir.join("source.pdf");
    tokio::fs::write(&pdf_path, bytes).await?;

    // Too many pixels for one page or the whole document: refused before an engine spends minutes drawing it. A PDF
    // whose pages can't be read here is left to the engine (and its timeout).
    if let Ok(sizes) = budget::page_sizes(bytes) {
        budget::check(&sizes, dpi).map_err(permanent)?;
    }
    let fingerprint = visualci_core::pdf::fingerprint_bytes(bytes);
    let (images, mut warnings) = match rasterize(config, engine, dpi, &pdf_path, dir).await {
        Ok(drawn) => drawn,
        Err(e) if e.chain().any(|c| c.is::<Encrypted>()) => {
            eprintln!("{e:#}");
            let (warning, structure) = encrypted::reported(fingerprint.method, bytes);
            let document_fingerprint = fingerprint.document;
            return Ok(Drawn {
                pages: vec![],
                files: vec![],
                document_fingerprint,
                warnings: vec![warning],
                encrypted: true,
                structure,
            });
        }
        Err(e) => return Err(e),
    };
    // The layout pass runs beside the text's, so it adds no time to the render's own budget.
    let layouts = async {
        if text_layout { layout::extract(&pdf_path, dir, images.len(), dpi).await } else { (Vec::new(), None) }
    };
    let ((texts, text_warning), (layouts, layout_warning)) =
        tokio::join!(text::extract(&pdf_path, dir, images.len()), layouts);
    warnings.extend(text_warning.into_iter().chain(layout_warning));

    let mut pages = Vec::with_capacity(images.len());
    let mut files = Vec::new();
    for (i, path) in images.iter().enumerate() {
        let png = tokio::fs::read(path).await?;
        let decoded = image::load_from_memory(&png).with_context(|| format!("page {}", i + 1))?.to_rgba8();
        let image_fingerprint = visualci_core::image_hash::fingerprint_rgba(&decoded);
        let sha256 = visualci_core::sha256_hex(&png);
        pages.push(Page {
            image: sha256.clone(),
            fingerprint: fingerprint.pages.get(i).cloned().unwrap_or_else(|| image_fingerprint.clone()),
            image_fingerprint,
            width: decoded.width(),
            height: decoded.height(),
            text: texts.get(i).cloned().unwrap_or_default(),
            layout: layouts.get(i).cloned().unwrap_or_default(),
        });
        files.push((sha256, png));
    }
    Ok(Drawn { pages, files, document_fingerprint: fingerprint.document, warnings, encrypted: false, structure: None })
}

/// Upload a render's page images to the URLs the API gives.
async fn upload(api: &Api, job: &Job, files: &[(String, Vec<u8>)], deadline: tokio::time::Instant) -> Result<()> {
    #[derive(Deserialize)]
    struct Uploads {
        upload_urls: std::collections::HashMap<String, String>,
    }
    let manifest: Vec<serde_json::Value> = files
        .iter()
        .map(|(sha, png)| serde_json::json!({ "sha256": sha, "size": png.len(), "content_type": "image/png" }))
        .collect();
    let uploads: Uploads = api
        .post_as(
            &format!("/internal/renderer/renders/{}/uploads", job.id),
            &serde_json::json!({ "files": manifest }),
            &job.token,
            deadline,
        )
        .await?;
    for (sha, png) in files {
        if let Some(url) = uploads.upload_urls.get(sha) {
            api.put_page(sha, url, png, deadline).await?;
        }
    }
    Ok(())
}

/// `visualci-renderer draw <pdf> [--engine E] [--dpi N] [--layout]`: draw a local PDF as a render would and print the outcome as
/// JSON: `{"pages": [{"width", "height"}...], "warnings": [...]}` (with `"encrypted": true` and no pages for an encrypted
/// PDF it can't open), or `{"error", "permanent"}` (and exit 1).
async fn draw_local(args: &[String]) -> Result<()> {
    let (mut pdf, mut engine, mut dpi, mut text_layout) = (None, "pdfbox".to_string(), 72u32, false);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--engine" => engine = it.next().context("--engine needs a value")?.clone(),
            "--dpi" => dpi = it.next().context("--dpi needs a value")?.parse()?,
            "--layout" => text_layout = true,
            other => pdf = Some(PathBuf::from(other)),
        }
    }
    let pdf = pdf.context("usage: visualci-renderer draw <pdf> [--engine pdfbox|mutool] [--dpi N] [--layout]")?;
    let config = Config {
        api_url: String::new(),
        token: String::new(),
        version: String::new(),
        pdfbox_cmd: std::env::var("PDFBOX_CMD")
            .unwrap_or_else(|_| "pdfbox-render".to_string())
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        heartbeat_file: None,
        once: true,
    };
    let bytes = tokio::fs::read(&pdf).await.with_context(|| format!("reading {}", pdf.display()))?;
    let dir = tempfile::tempdir()?;
    let started = std::time::Instant::now();
    let drawn = draw(&config, &engine, dpi, text_layout, &bytes, dir.path());
    let result = tokio::time::timeout(RENDER_TIMEOUT, drawn).await;
    let seconds = started.elapsed().as_secs_f64();
    let (body, ok) = match result {
        Ok(Ok(drawn)) => {
            let pages: Vec<_> = drawn
                .pages
                .iter()
                .map(|p| serde_json::json!({ "width": p.width, "height": p.height, "layout": p.layout }))
                .collect();
            let mut body = serde_json::json!({ "pages": pages, "warnings": drawn.warnings, "seconds": seconds });
            if drawn.encrypted {
                body["encrypted"] = serde_json::json!(true);
                body["structure"] = serde_json::json!(drawn.structure);
            }
            (body, true)
        }
        Ok(Err(e)) => {
            let mut body = failure_body(&e);
            body["permanent"] = serde_json::json!(is_permanent(&e));
            body["seconds"] = serde_json::json!(seconds);
            (body, false)
        }
        Err(_) => (serde_json::json!({ "error": "timed out", "permanent": false, "seconds": seconds }), false),
    };
    println!("{}", serde_json::to_string(&body)?);
    if !ok {
        std::process::exit(1);
    }
    Ok(())
}

/// Exit code of VisualCI's PDFBox rasterizer (docker/renderer/VisualciRender.java) for a PDF it can't read. It exits 3
/// when it runs out of memory and 5 when it can't write a page, both worth another attempt.
const PDFBOX_UNREADABLE: i32 = 4;
/// What VisualCI's PDFBox rasterizer prints on stdout before each warning.
const WARNING_PREFIX: &str = "visualci-warning: ";

/// Whether an engine's failure is the PDF's own, the same on every attempt: PDFBox's "can't read this PDF" exit, and
/// MuPDF's errors (it exits 1) other than running out of memory or disk, or failing to open a file (an allocation
/// whose size overflows is the PDF's own). Anything else (out
/// of memory, a page that couldn't be written, killed by a signal, an unexpected exit) may go another way next time.
fn failure_is_permanent(engine_name: &str, code: Option<i32>, stderr: &str) -> bool {
    match (engine_name, code) {
        ("pdfbox", Some(code)) => code == PDFBOX_UNREADABLE,
        ("mutool", Some(1)) => {
            let stderr = stderr.to_lowercase();
            // An allocation the PDF asks for that can't exist (`malloc (… bytes) failed (size_t overflow)`) fails the
            // same way every time.
            stderr.contains("size_t overflow")
                || ![
                    "out of memory",
                    "cannot allocate",
                    // fz_malloc, fz_calloc and fz_realloc: `malloc (N bytes) failed`, `calloc (N x M bytes) failed`.
                    "bytes) failed",
                    // fz_malloc_no_throw's injected failures and the like: `hit upon malloc failure`.
                    "hit upon malloc",
                    "no space left",
                    "cannot open file",
                ]
                .iter()
                .any(|transient| stderr.contains(transient))
        }
        _ => false,
    }
}

/// Rasterize every page. Returns the PNG paths in page order, and the engine's warnings.
async fn rasterize(
    config: &Config,
    engine_name: &str,
    dpi: u32,
    pdf: &Path,
    dir: &Path,
) -> Result<(Vec<PathBuf>, Vec<String>)> {
    let out = dir.join("pages");
    tokio::fs::create_dir_all(&out).await?;
    let (program, args): (String, Vec<String>) = match engine_name {
        // `pdfbox render`, the command DocSpring's acceptance tests have always used (so baselines carry over), with
        // its failures classified and forms whose appearances can't be refreshed drawn anyway.
        "pdfbox" => {
            let (program, rest) = config.pdfbox_cmd.split_first().ok_or_else(|| anyhow!("PDFBOX_CMD is empty"))?;
            let mut args = rest.to_vec();
            args.extend(
                ["-format", "png", "-dpi", &dpi.to_string(), "-quality", "0.9", "-outputPrefix"].map(str::to_string),
            );
            args.push(out.join("page").display().to_string());
            args.push("--input".to_string());
            args.push(pdf.display().to_string());
            (program.clone(), args)
        }
        "mutool" => (
            "mutool".to_string(),
            vec![
                "draw".to_string(),
                "-q".to_string(),
                "-r".to_string(),
                dpi.to_string(),
                "-o".to_string(),
                out.join("page-%d.png").display().to_string(),
                pdf.display().to_string(),
            ],
        ),
        // The server's or this image's configuration, not the PDF: another renderer may know it.
        other => bail!("unknown renderer engine {other}"),
    };
    let output =
        engine(&program).args(&args).kill_on_drop(true).output().await.with_context(|| format!("running {program}"))?;
    let warnings: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| l.strip_prefix(WARNING_PREFIX))
        .map(str::to_string)
        .collect();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        // The rasterizer's own one-line reason when it gave one, else the start of what the engine printed.
        let detail = stderr
            .lines()
            .find_map(|l| l.strip_prefix("visualci-error: "))
            .map_or_else(|| stderr.chars().take(2000).collect::<String>(), str::to_string);
        let message = format!("{program} failed ({}): {detail}", output.status);
        if failure_is_encrypted(engine_name, output.status.code(), &stderr) {
            return Err(anyhow::Error::new(Encrypted(message)));
        }
        return Err(if failure_is_permanent(engine_name, output.status.code(), &stderr) {
            permanent(message)
        } else {
            anyhow!(message)
        });
    }
    let mut pages: Vec<(u32, PathBuf)> = std::fs::read_dir(&out)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter_map(|p| {
            let stem = p.file_stem()?.to_str()?.to_string();
            let n: u32 = stem.strip_prefix("page-")?.parse().ok()?;
            Some((n, p))
        })
        .collect();
    pages.sort_by_key(|(n, _)| *n);
    if pages.is_empty() {
        // The engine exited cleanly yet wrote nothing: more likely this pod's disk or temp directory than the PDF (the
        // rasterizer exits 4 for a PDF it can't read, and fails a document where no page draws), so another attempt
        // may draw it.
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail: String = stderr
            .lines()
            .filter(|l| l.contains("Exception") || l.contains("Error") || l.starts_with("\tat "))
            .take(8)
            .collect::<Vec<_>>()
            .join("\n");
        bail!("{program} produced no pages{}", if detail.is_empty() { String::new() } else { format!(": {detail}") });
    }
    Ok((pages.into_iter().map(|(_, p)| p).collect(), warnings))
}

/// A PDF engine's command, with only the environment it needs to run: never the renderer token, which code a malicious
/// PDF ran inside the engine could otherwise read and use.
pub(crate) fn engine(program: &str) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    for name in ["PATH", "HOME", "LANG", "TMPDIR", "JAVA_HOME", "JAVA_TOOL_OPTIONS"] {
        if let Ok(value) = std::env::var(name) {
            command.env(name, value);
        }
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A server answering each request with the next status in `statuses` (the last one again after that), counting
    /// the requests.
    async fn server(statuses: Vec<u16>) -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                let n = seen.fetch_add(1, Ordering::SeqCst);
                let status = statuses[n.min(statuses.len() - 1)];
                let mut buf = vec![0u8; 65536];
                let _ = socket.read(&mut buf).await;
                let body = if status == 200 { r#"{"state":"verifying"}"# } else { r#"{"error":"no"}"# };
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        (url, count)
    }

    fn api(url: &str) -> Api {
        let config = Config {
            api_url: url.to_string(),
            token: "t".to_string(),
            version: "1".to_string(),
            pdfbox_cmd: vec![],
            heartbeat_file: None,
            once: true,
        };
        Api::new(config).unwrap()
    }

    fn within(d: Duration) -> tokio::time::Instant {
        tokio::time::Instant::now() + d
    }

    fn job() -> Job {
        Job {
            id: 798,
            engine: "pdfbox".to_string(),
            dpi: 140,
            source_url: String::new(),
            source_sha256: String::new(),
            token: "claim".to_string(),
            text_layout: false,
        }
    }

    #[tokio::test]
    async fn a_report_answered_with_503s_is_sent_again_until_the_server_takes_it() {
        let (url, count) = server(vec![503, 502, 200]).await;
        api(&url).complete(&job(), serde_json::json!({ "pages": [] }), within(Duration::from_secs(30))).await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn a_report_the_server_refuses_is_not_sent_again() {
        let (url, count) = server(vec![401]).await;
        let e = api(&url).complete(&job(), serde_json::json!({}), within(Duration::from_secs(30))).await.unwrap_err();
        assert!(format!("{e:#}").contains("401"), "{e:#}");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_report_gives_up_after_its_retry_budget() {
        let (url, count) = server(vec![503]).await;
        let started = std::time::Instant::now();
        let e = api(&url).complete(&job(), serde_json::json!({}), within(Duration::from_secs(3))).await.unwrap_err();
        assert!(format!("{e:#}").contains("503"), "{e:#}");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        assert!(count.load(Ordering::SeqCst) >= 2, "tried more than once");
    }

    #[tokio::test]
    async fn a_report_never_outlasts_its_claim_even_when_the_server_hangs() {
        // The server takes the connection and never answers: each try's timeout is cut to the time left, so the report
        // gives up by the claim's deadline (the server would hand the render to another renderer after it).
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        let started = std::time::Instant::now();
        let e = api(&url).complete(&job(), serde_json::json!({}), within(Duration::from_secs(2))).await.unwrap_err();
        assert!(started.elapsed() < Duration::from_millis(2500), "{:?}: {e:#}", started.elapsed());
    }

    #[tokio::test]
    async fn a_whole_render_ends_within_its_claim() {
        // A server answering everything with 503s (the PDF's download, then the report): the render and its retried
        // report all end by the claim's deadline.
        let (url, _) = server(vec![503]).await;
        let mut api = api(&url);
        api.claim_budget = Duration::from_secs(3);
        let mut job = job();
        job.source_url = format!("{url}/source.pdf");
        let started = std::time::Instant::now();
        process(&api, &job).await;
        assert!(started.elapsed() < Duration::from_millis(3500), "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn a_page_image_upload_is_sent_again_on_a_5xx() {
        let (url, count) = server(vec![503, 200]).await;
        api(&url).put_page("abc", &format!("{url}/blobs/abc"), b"png", within(Duration::from_secs(30))).await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2);
        let (url, count) = server(vec![403]).await;
        api(&url)
            .put_page("abc", &format!("{url}/blobs/abc"), b"png", within(Duration::from_secs(30)))
            .await
            .unwrap_err();
        assert_eq!(count.load(Ordering::SeqCst), 1, "a refused upload isn't sent again");
    }

    #[tokio::test]
    async fn a_report_is_sent_again_after_a_connection_error() {
        // Nothing listens on the port at first: the report waits and tries again once the server is up.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let url = format!("http://{addr}");
        let api = api(&url);
        let up = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let _ = socket.read(&mut buf).await;
            let body = r#"{"state":"done"}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        });
        api.complete(&job(), serde_json::json!({}), within(Duration::from_secs(30))).await.unwrap();
        up.await.unwrap();
    }

    #[tokio::test]
    async fn the_heartbeat_is_touched_while_a_render_is_in_hand() {
        // A report the server keeps refusing with 503s holds the renderer for its retry budget: the heartbeat keeps
        // being touched meanwhile, so the liveness probe doesn't restart it mid-report.
        let (url, _) = server(vec![503]).await;
        let dir = tempfile::tempdir().unwrap();
        let heartbeat = dir.path().join("heartbeat");
        let mut api = api(&url);
        api.claim_budget = Duration::from_secs(3);
        api.config.heartbeat_file = Some(heartbeat.clone());
        api.heartbeat_every = Duration::from_millis(100);
        let mut job = job();
        job.source_url = format!("{url}/source.pdf");
        let processing = tokio::spawn(async move { process(&api, &job).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        let first = std::fs::read_to_string(&heartbeat).unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let later = std::fs::read_to_string(&heartbeat).unwrap();
        assert_ne!(first, later, "touched again while the report was being retried");
        processing.await.unwrap();
    }

    #[test]
    fn pdfbox_failures_are_permanent_only_for_a_pdf_it_cant_read() {
        assert!(failure_is_permanent("pdfbox", Some(4), "visualci-error: End-of-File, expected line"));
        for code in [1, 3, 5, 137] {
            assert!(!failure_is_permanent("pdfbox", Some(code), ""), "exit {code}");
        }
        // Killed by a signal.
        assert!(!failure_is_permanent("pdfbox", None, ""));
    }

    #[test]
    fn mupdf_errors_are_permanent_unless_memory_disk_or_files_ran_out() {
        assert!(failure_is_permanent("mutool", Some(1), "error: cannot recognize xref format\nerror: cannot draw"));
        for stderr in [
            "error: out of memory",
            "error: malloc: Cannot allocate memory",
            "error: cannot write: No space left on device",
            "error: cannot open file '/tmp/x/page-1.png': Permission denied",
            "error: malloc (1048576 bytes) failed",
            "error: calloc (4096 x 4096 bytes) failed",
            "error: realloc (12 bytes) failed",
            "error: hit upon malloc failure",
        ] {
            assert!(!failure_is_permanent("mutool", Some(1), stderr), "{stderr}");
        }
        assert!(failure_is_permanent(
            "mutool",
            Some(1),
            "error: malloc (4294967296 x 8 bytes) failed (size_t overflow)"
        ));
        assert!(!failure_is_permanent("mutool", Some(2), "error: cannot recognize xref format"));
        assert!(!failure_is_permanent("mutool", None, ""));
        assert!(!failure_is_permanent("other", Some(4), ""));
    }

    fn config_running(pdfbox_cmd: &[&str]) -> Config {
        Config {
            api_url: String::new(),
            token: String::new(),
            version: String::new(),
            pdfbox_cmd: pdfbox_cmd.iter().map(|s| (*s).to_string()).collect(),
            heartbeat_file: None,
            once: true,
        }
    }

    #[tokio::test]
    async fn an_engine_that_exits_cleanly_with_no_pages_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("source.pdf");
        std::fs::write(&pdf, b"%PDF-1.4").unwrap();
        // `true` takes the rasterizer's arguments, exits 0 and writes nothing, as a full disk might leave it.
        let e = rasterize(&config_running(&["true"]), "pdfbox", 72, &pdf, dir.path()).await.unwrap_err();
        assert!(format!("{e:#}").contains("produced no pages"), "{e:#}");
        assert!(!is_permanent(&e), "transient: {e:#}");
    }

    #[tokio::test]
    async fn an_unknown_engine_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let e = rasterize(&config_running(&["true"]), "pdfium", 72, &dir.path().join("x.pdf"), dir.path())
            .await
            .unwrap_err();
        assert!(format!("{e:#}").contains("unknown renderer engine pdfium"), "{e:#}");
        assert!(!is_permanent(&e), "a configuration error, not the PDF: {e:#}");
    }

    #[test]
    fn a_failure_body_says_permanent_only_for_a_permanent_failure() {
        let body = failure_body(&permanent("pdfbox failed: End-of-File").context("drawing the PDF"));
        assert_eq!(
            body,
            serde_json::json!({ "error": "drawing the PDF: pdfbox failed: End-of-File", "permanent": true })
        );
        let body = failure_body(&anyhow!("pdfbox failed (exit status: 3): out of memory"));
        assert_eq!(body, serde_json::json!({ "error": "pdfbox failed (exit status: 3): out of memory" }));
    }
}
