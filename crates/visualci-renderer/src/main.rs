//! VisualCI's renderer. Runs in a sandbox (gVisor, no service-account token, egress only to the API and object
//! storage) and never sees the database: it claims a render from the API, downloads the PDF from a presigned URL,
//! rasterizes it, extracts each page's text, fingerprints each page, uploads the PNGs to presigned URLs and reports
//! the pages back.
//!
//! Configuration (environment):
//! - `VISUALCI_API_URL`: the app's URL, e.g. `http://visualci-web:5150`.
//! - `VISUALCI_RENDERER_TOKEN`: the shared renderer token.
//! - `VISUALCI_RENDERER_VERSION`: this image's version (part of every render cache key).
//! - `PDFBOX_CMD`: how to run PDFBox's CLI (default `pdfbox`, a wrapper script in the image).
//! - `VISUALCI_HEARTBEAT_FILE`: touched after every poll, for the container's liveness probe.
//! - `VISUALCI_ONCE`: process at most one render, then exit (tests).

mod budget;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

const IDLE_POLL: Duration = Duration::from_secs(2);
const ERROR_BACKOFF: Duration = Duration::from_secs(10);
/// A render taking longer than this is killed and reported as failed.
const RENDER_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_PDF_BYTES: usize = 200 * 1024 * 1024;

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
                .unwrap_or_else(|_| "pdfbox".to_string())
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
}

#[derive(Debug, Serialize)]
struct Page {
    image: String,
    image_fingerprint: String,
    fingerprint: String,
    width: u32,
    height: u32,
    text: String,
}

struct Api {
    config: Config,
    http: reqwest::Client,
}

impl Api {
    async fn post<T: serde::de::DeserializeOwned>(&self, path: &str, body: &serde_json::Value) -> Result<T> {
        self.post_as(path, body, None).await
    }

    /// POST with a render's claim token (`X-Render-Token`) as well as the renderer token.
    async fn post_as<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &serde_json::Value,
        render_token: Option<&str>,
    ) -> Result<T> {
        let mut request =
            self.http.post(format!("{}{path}", self.config.api_url)).bearer_auth(&self.config.token).json(body);
        if let Some(t) = render_token {
            request = request.header("x-render-token", t);
        }
        let response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            bail!("POST {path}: HTTP {status}: {}", response.text().await.unwrap_or_default());
        }
        Ok(response.json().await?)
    }

    async fn claim(&self) -> Result<Option<Job>> {
        #[derive(Deserialize)]
        struct Claimed {
            job: Option<Job>,
        }
        let claimed: Claimed = self
            .post("/internal/renderer/claim", &serde_json::json!({ "renderer_version": self.config.version }))
            .await?;
        Ok(claimed.job)
    }

    async fn complete(&self, job: &Job, body: serde_json::Value) -> Result<()> {
        let path = format!("/internal/renderer/renders/{}/complete", job.id);
        let _: serde_json::Value = self.post_as(&path, &body, Some(&job.token)).await?;
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let config = Config::from_env()?;
    let api =
        Api { http: reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?, config: config.clone() };
    eprintln!("visualci-renderer {} polling {}", config.version, config.api_url);

    // On SIGTERM (a rollout) or SIGINT, finish the render in hand, report it, and exit; an idle renderer exits at
    // once. The pod's termination grace period must cover RENDER_TIMEOUT.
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
        if let Some(path) = &config.heartbeat_file {
            let _ = tokio::fs::write(path, chrono_now()).await;
        }
        match api.claim().await {
            Ok(Some(job)) => {
                let id = job.id;
                eprintln!("render {id}: {} at {} dpi", job.engine, job.dpi);
                let result = tokio::time::timeout(RENDER_TIMEOUT, render(&api, &job)).await;
                let body = match result {
                    Ok(Ok((pages, document_fingerprint))) => {
                        eprintln!("render {id}: {} pages", pages.len());
                        serde_json::json!({ "pages": pages, "document_fingerprint": document_fingerprint })
                    }
                    Ok(Err(e)) => {
                        eprintln!("render {id} failed: {e:#}");
                        serde_json::json!({ "error": format!("{e:#}") })
                    }
                    Err(_) => serde_json::json!({ "error": format!("timed out after {}s", RENDER_TIMEOUT.as_secs()) }),
                };
                if let Err(e) = api.complete(&job, body).await {
                    eprintln!("render {id}: reporting failed: {e:#}");
                }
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
async fn render(api: &Api, job: &Job) -> Result<(Vec<Page>, String)> {
    let dir = tempfile::tempdir()?;
    let pdf_path = dir.path().join("source.pdf");
    // Read in chunks and stop at the limit, rather than take whatever the bucket sends into memory first.
    let mut response = api.http.get(&job.source_url).send().await?.error_for_status()?;
    if response.content_length().is_some_and(|n| n > MAX_PDF_BYTES as u64) {
        bail!("the PDF is larger than {MAX_PDF_BYTES} bytes");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > MAX_PDF_BYTES {
            bail!("the PDF is larger than {MAX_PDF_BYTES} bytes");
        }
        bytes.extend_from_slice(&chunk);
    }
    let sha = visualci_core::sha256_hex(&bytes);
    if sha != job.source_sha256 {
        bail!("downloaded PDF has SHA-256 {sha}, expected {}", job.source_sha256);
    }
    tokio::fs::write(&pdf_path, &bytes).await?;

    // Too many pixels for one page or the whole document: refused before an engine spends minutes drawing it. A PDF
    // whose pages can't be read here is left to the engine (and its timeout).
    if let Ok(sizes) = budget::page_sizes(&bytes) {
        budget::check(&sizes, job.dpi).map_err(|e| anyhow!(e))?;
    }
    let fingerprint = visualci_core::pdf::fingerprint_bytes(&bytes);
    let images = rasterize(&api.config, job, &pdf_path, dir.path()).await?;
    let texts = extract_text(&pdf_path, dir.path(), images.len()).await;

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
        });
        files.push((sha256, png));
    }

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
            Some(&job.token),
        )
        .await?;
    for (sha, png) in files {
        if let Some(url) = uploads.upload_urls.get(&sha) {
            api.http
                .put(url)
                .header("content-type", "image/png")
                .body(png)
                .send()
                .await?
                .error_for_status()
                .with_context(|| format!("uploading page image {sha}"))?;
        }
    }
    Ok((pages, fingerprint.document))
}

/// Rasterize every page. Returns the PNG paths in page order.
async fn rasterize(config: &Config, job: &Job, pdf: &Path, dir: &Path) -> Result<Vec<PathBuf>> {
    let out = dir.join("pages");
    tokio::fs::create_dir_all(&out).await?;
    let (program, args): (String, Vec<String>) = match job.engine.as_str() {
        // The same command DocSpring's acceptance tests have always used, so baselines carry over.
        "pdfbox" => {
            let (program, rest) = config.pdfbox_cmd.split_first().ok_or_else(|| anyhow!("PDFBOX_CMD is empty"))?;
            let mut args = rest.to_vec();
            args.extend(
                ["render", "-format", "png", "-dpi", &job.dpi.to_string(), "-quality", "0.9", "-outputPrefix"]
                    .map(str::to_string),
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
                job.dpi.to_string(),
                "-o".to_string(),
                out.join("page-%d.png").display().to_string(),
                pdf.display().to_string(),
            ],
        ),
        other => bail!("unknown renderer engine {other}"),
    };
    let output =
        engine(&program).args(&args).kill_on_drop(true).output().await.with_context(|| format!("running {program}"))?;
    if !output.status.success() {
        bail!(
            "{program} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).chars().take(2000).collect::<String>()
        );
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
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail: String = stderr
            .lines()
            .filter(|l| l.contains("Exception") || l.contains("Error") || l.starts_with("\tat "))
            .take(8)
            .collect::<Vec<_>>()
            .join("\n");
        bail!("{program} produced no pages{}", if detail.is_empty() { String::new() } else { format!(": {detail}") });
    }
    Ok(pages.into_iter().map(|(_, p)| p).collect())
}

/// A PDF engine's command, with only the environment it needs to run: never the renderer token, which code a malicious
/// PDF ran inside the engine could otherwise read and use.
fn engine(program: &str) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    for name in ["PATH", "HOME", "LANG", "TMPDIR", "JAVA_HOME", "JAVA_TOOL_OPTIONS"] {
        if let Ok(value) = std::env::var(name) {
            command.env(name, value);
        }
    }
    command
}

/// Each page's text, via mutool. Text is a help for reviewers and page alignment, so a failure gives empty text.
async fn extract_text(pdf: &Path, dir: &Path, pages: usize) -> Vec<String> {
    let out = dir.join("text");
    if tokio::fs::create_dir_all(&out).await.is_err() {
        return vec![String::new(); pages];
    }
    let status = engine("mutool")
        .args(["draw", "-q", "-F", "txt", "-o"])
        .arg(out.join("page-%d.txt"))
        .arg(pdf)
        .kill_on_drop(true)
        .status()
        .await;
    if !matches!(status, Ok(s) if s.success()) {
        return vec![String::new(); pages];
    }
    (1..=pages)
        .map(|n| std::fs::read_to_string(out.join(format!("page-{n}.txt"))).unwrap_or_default().trim_end().to_string())
        .collect()
}
