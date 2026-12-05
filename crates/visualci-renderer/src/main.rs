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
//! - `VISUALCI_HEARTBEAT_FILE`: touched after every poll, for the container's liveness probe.
//! - `VISUALCI_ONCE`: process at most one render, then exit (tests).
//!
//! `visualci-renderer draw <pdf> [--engine pdfbox|mutool] [--dpi N]` draws a local PDF the way a render would, with no
//! API, and prints what the render would report (its pages' sizes, warnings, or its error and whether it's permanent)
//! as JSON. CI runs it on the image against `tests/fixtures` (scripts/ci/renderer-fixtures.sh).
//!
//! A failure is permanent when another attempt would meet it again: the PDF itself can't be read or drawn (PDFBox's
//! parse and render errors, MuPDF's errors, no pages, a page too big). The server doesn't draw such a render again,
//! so one malformed PDF isn't three failures. Timeouts, running out of memory, a killed engine and storage or API
//! errors are transient, and the next build that needs the PDF draws it again (sc-10019).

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
struct Drawn {
    pages: Vec<Page>,
    files: Vec<(String, Vec<u8>)>,
    document_fingerprint: String,
    warnings: Vec<String>,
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("draw") {
        return draw_local(&args[1..]).await;
    }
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
                    Ok(Ok(drawn)) => {
                        eprintln!("render {id}: {} pages", drawn.pages.len());
                        let mut body = serde_json::json!({
                            "pages": drawn.pages, "document_fingerprint": drawn.document_fingerprint,
                        });
                        if !drawn.warnings.is_empty() {
                            body["warnings"] = serde_json::json!(drawn.warnings);
                        }
                        body
                    }
                    Ok(Err(e)) => {
                        eprintln!("render {id} failed{}: {e:#}", if is_permanent(&e) { " (permanent)" } else { "" });
                        failure_body(&e)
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
async fn render(api: &Api, job: &Job) -> Result<Drawn> {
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
    let drawn = draw(&api.config, &job.engine, job.dpi, &bytes, dir.path()).await?;
    upload(api, job, &drawn.files).await?;
    Ok(drawn)
}

/// Draw a PDF's pages in `dir`, with each page's text and fingerprints.
async fn draw(config: &Config, engine: &str, dpi: u32, bytes: &[u8], dir: &Path) -> Result<Drawn> {
    let pdf_path = dir.join("source.pdf");
    tokio::fs::write(&pdf_path, bytes).await?;

    // Too many pixels for one page or the whole document: refused before an engine spends minutes drawing it. A PDF
    // whose pages can't be read here is left to the engine (and its timeout).
    if let Ok(sizes) = budget::page_sizes(bytes) {
        budget::check(&sizes, dpi).map_err(permanent)?;
    }
    let fingerprint = visualci_core::pdf::fingerprint_bytes(bytes);
    let (images, warnings) = rasterize(config, engine, dpi, &pdf_path, dir).await?;
    let texts = extract_text(&pdf_path, dir, images.len()).await;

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
    Ok(Drawn { pages, files, document_fingerprint: fingerprint.document, warnings })
}

/// Upload a render's page images to the URLs the API gives.
async fn upload(api: &Api, job: &Job, files: &[(String, Vec<u8>)]) -> Result<()> {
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
        if let Some(url) = uploads.upload_urls.get(sha) {
            api.http
                .put(url)
                .header("content-type", "image/png")
                .body(png.clone())
                .send()
                .await?
                .error_for_status()
                .with_context(|| format!("uploading page image {sha}"))?;
        }
    }
    Ok(())
}

/// `visualci-renderer draw <pdf> [--engine E] [--dpi N]`: draw a local PDF as a render would and print the outcome as
/// JSON: `{"pages": [{"width", "height"}...], "warnings": [...]}`, or `{"error", "permanent"}` (and exit 1).
async fn draw_local(args: &[String]) -> Result<()> {
    let (mut pdf, mut engine, mut dpi) = (None, "pdfbox".to_string(), 72u32);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--engine" => engine = it.next().context("--engine needs a value")?.clone(),
            "--dpi" => dpi = it.next().context("--dpi needs a value")?.parse()?,
            other => pdf = Some(PathBuf::from(other)),
        }
    }
    let pdf = pdf.context("usage: visualci-renderer draw <pdf> [--engine pdfbox|mutool] [--dpi N]")?;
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
    let result = tokio::time::timeout(RENDER_TIMEOUT, draw(&config, &engine, dpi, &bytes, dir.path())).await;
    let seconds = started.elapsed().as_secs_f64();
    let (body, ok) = match result {
        Ok(Ok(drawn)) => {
            let pages: Vec<_> =
                drawn.pages.iter().map(|p| serde_json::json!({ "width": p.width, "height": p.height })).collect();
            (serde_json::json!({ "pages": pages, "warnings": drawn.warnings, "seconds": seconds }), true)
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
        other => return Err(permanent(format!("unknown renderer engine {other}"))),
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
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail: String = stderr
            .lines()
            .filter(|l| l.contains("Exception") || l.contains("Error") || l.starts_with("\tat "))
            .take(8)
            .collect::<Vec<_>>()
            .join("\n");
        return Err(permanent(format!(
            "{program} produced no pages{}",
            if detail.is_empty() { String::new() } else { format!(": {detail}") }
        )));
    }
    Ok((pages.into_iter().map(|(_, p)| p).collect(), warnings))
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

#[cfg(test)]
mod tests {
    use super::*;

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
