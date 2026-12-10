//! `visualci report`: the results folder's run (local, or fetched from CI) as a page anyone can open from a CI
//! artifact, with no server (Local VisualCI, sc-12046). It's `visualci review`'s screens, read-only: the CLI puts every
//! answer they read into the page as JSON (frontend/src/lib/report.ts), and each image either inside it (`html`, one
//! file) or beside it (`zip`, `index.html` and `images/`). It reads the results as verify wrote them, checked against
//! visualci.yml's mappings, and never runs the comparison again.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use base64::Engine as _;
use serde_json::{Value, json};
use visualci_core::local::manifest::{self, Manifest};

use super::review::pages::{content_type, image_file};
use super::review::ui::{REPORT_CSS, REPORT_JS};
use super::review_api::{self as api, Reviews};
use super::review_guard::IMAGES;
use super::verify;

/// Above this many bytes of images, one HTML file is slow to open: html says so, and suggests zip.
const LARGE: usize = 50 * 1024 * 1024;

/// What `visualci report` writes.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// One HTML file with everything inside it.
    Html,
    /// A zip holding index.html and the images beside it.
    Zip,
}

/// `visualci report`'s arguments.
#[derive(clap::Args)]
pub struct ReportArgs {
    /// html (one file that opens by double-clicking) or zip (the page and its images apart, for a big run).
    #[arg(long, value_enum, default_value = "html")]
    pub format: Format,
    /// Where to write it. Default: report.html (or report.zip) in the results folder.
    #[arg(long)]
    pub out: Option<PathBuf>,
    #[command(flatten)]
    pub fetched: super::review_fetched::Start,
}

/// Writes the report and prints its path. Errors (no results, a manifest that doesn't fit the mappings, no screens in
/// this build) exit 2, through main.
///
/// # Errors
/// When there's nothing to report or the file can't be written.
pub fn run(args: &ReportArgs) -> Result<()> {
    let path =
        crate::client::timed(|| "wrote the report".into(), || write(args.format, args.out.clone(), args.fetched))?;
    println!("{}", path.display());
    Ok(())
}

/// Writes the report for the results folder, and returns where. A run `visualci fetch` brought from CI is compared
/// here first, as `visualci review` compares it (`start` says how), and the report shows that comparison.
///
/// # Errors
/// As [`run`], and what that comparison refuses.
pub fn write(format: Format, out: Option<PathBuf>, start: super::review_fetched::Start) -> Result<PathBuf> {
    anyhow::ensure!(
        !REPORT_JS.is_empty(),
        "this visualci was built without its report screens (run `pnpm build:local` in frontend/, then build again)"
    );
    let mut layout = verify::layout()?;
    let results = layout.results.clone();
    // A run `visualci fetch` brought is CI's: its new files compared here, and its commit and branch, not this
    // checkout's. `fetched` holds the comparison's folder until the report is written
    let mut fetched = super::review_fetched::read(&layout)?;
    let manifest = match fetched.as_mut() {
        Some(f) => super::review_fetched::compare(&mut layout, f, start)?,
        None => Manifest::read(&layout.results, &layout.mappings)
            .map_err(|e| anyhow::anyhow!("{e} (run `visualci verify` first)"))?,
    };
    let run = match &fetched {
        Some(f) => super::review_fetched::ci_run(super::review::run_of(&layout, &manifest), f),
        None => super::review::run_of(&layout, &manifest),
    };
    // Made in a CI job (not here from a fetched run): its reader fetches the run before reviewing it
    let in_ci = fetched.is_none() && std::env::var("CI").is_ok_and(|v| !v.is_empty() && v != "false");
    let mut answers = answers(&manifest, &run, in_ci);
    let mut images = Images { results: &layout.results, manifest: &manifest, format, files: BTreeMap::new(), bytes: 0 };
    for answer in answers.values_mut() {
        read_only(answer);
        images.replace(answer)?;
    }
    if format == Format::Html && images.bytes > LARGE {
        eprintln!(
            "visualci: the report holds {} MB of images, which makes one HTML file slow to open: `--format zip` keeps them apart",
            images.bytes / (1024 * 1024)
        );
    }
    let html = page(&run.project, &answers)?;
    let name = if format == Format::Html { "report.html" } else { "report.zip" };
    let path = out.unwrap_or_else(|| results.join(name));
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    match format {
        Format::Html => std::fs::write(&path, html).with_context(|| format!("writing {}", path.display()))?,
        Format::Zip => zip(&path, &html, &images.files)?,
    }
    Ok(path)
}

/// Every answer the screens read, by API path: what `visualci review` serves for this run.
fn answers(m: &Manifest, run: &api::Run, in_ci: bool) -> BTreeMap<String, Value> {
    const TOKEN: &str = "report";
    let reviews = Reviews::new();
    let project = format!("/api/ui/orgs/{}/projects/{}", api::ORG, run.project);
    let build = format!("{project}/builds/{}", api::BUILD);
    let mut out = BTreeMap::from([
        (
            "/api/local/info".to_string(),
            json!({
                "project": run.project,
                "references": run.references,
                "build": format!("/{}/{}/builds/{}", api::ORG, run.project, api::BUILD),
                "report": true,
                "ci": in_ci,
            }),
        ),
        ("/api/ui/me".to_string(), api::me(run)),
        (project.clone(), api::project(m, run, &reviews)),
        (build.clone(), api::build(TOKEN, m, run, &reviews, Vec::new())),
    ]);
    for e in &m.snapshots {
        out.insert(format!("{build}/snapshots/{}", api::id(&e.name)), api::snapshot(TOKEN, e, &reviews));
    }
    out
}

/// A report reviews nothing: every `can_review` is false, so no screen offers approve, reject or a variant.
fn read_only(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if key == "can_review" {
                    *v = Value::Bool(false);
                } else {
                    read_only(v);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(read_only),
        _ => {}
    }
}

/// The run's images: each address review would serve becomes the image itself (html) or a file beside the page (zip).
struct Images<'a> {
    results: &'a Path,
    manifest: &'a Manifest,
    format: Format,
    /// For zip: each file's name in the archive, and its copy in the results folder.
    files: BTreeMap<String, PathBuf>,
    bytes: usize,
}

impl Images<'_> {
    fn replace(&mut self, value: &mut Value) -> Result<()> {
        match value {
            Value::String(s) if s.starts_with(IMAGES) => *s = self.image(s)?,
            Value::Object(map) => map.values_mut().try_for_each(|v| self.replace(v))?,
            Value::Array(items) => items.iter_mut().try_for_each(|v| self.replace(v))?,
            _ => {}
        }
        Ok(())
    }

    /// `/api/local/images/<id>/<position>/<side>?s=…` → a `data:` address, or `images/<id>-<position>-<side>.<ext>`.
    /// Only a copy the manifest names, at the path [`manifest::copy_path`] gives (the manifest was checked).
    fn image(&mut self, url: &str) -> Result<String> {
        let path = url[IMAGES.len()..].split('?').next().unwrap_or_default();
        let parts: Vec<&str> = path.split('/').collect();
        let [id, position, side] = parts[..] else { anyhow::bail!("an image address the report can't read: {url}") };
        let position: u32 = position.parse().with_context(|| format!("an image address's page: {url}"))?;
        let file = image_file(self.manifest, id, position, side)
            .with_context(|| format!("no image for {url} in the results folder"))?;
        let copy = manifest::copy_path(self.results, file);
        let ext = file.rsplit_once('.').map_or("png", |(_, e)| e);
        let name = format!("images/{id}-{position}-{side}.{ext}");
        if self.format == Format::Zip {
            self.bytes += std::fs::metadata(&copy).map_or(0, |m| usize::try_from(m.len()).unwrap_or(usize::MAX));
            self.files.insert(name.clone(), copy);
            return Ok(name);
        }
        let bytes = std::fs::read(&copy).with_context(|| format!("reading {}", copy.display()))?;
        self.bytes += bytes.len();
        Ok(format!("data:{};base64,{}", content_type(file), base64::engine::general_purpose::STANDARD.encode(bytes)))
    }
}

/// The page: the screens' stylesheet, script and the answers, all inside it. A page opened from a file can't load
/// module scripts beside it, so even the zip's index.html holds them.
fn page(project: &str, answers: &BTreeMap<String, Value>) -> Result<String> {
    // Nothing inside a <script> may close it or open a comment: every `<` is written `\u003c` (the same text in JSON)
    let data = serde_json::to_string(answers)?.replace('<', "\\u003c");
    let js = String::from_utf8_lossy(REPORT_JS).replace("</script", "<\\/script");
    let css = String::from_utf8_lossy(REPORT_CSS).replace("</style", "<\\/style");
    let title = html_escape(&format!("VisualCI report: {project}"));
    Ok(format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"UTF-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\
         <meta name=\"color-scheme\" content=\"light dark\">\n<title>{title}</title>\n\
         <script>try{{var t=localStorage.getItem('vci-theme');if(t==='light'||t==='dark')document.documentElement.dataset.theme=t}}catch(e){{}}</script>\n\
         <style>{css}</style>\n\
         <script id=\"visualci-report\" type=\"application/json\">{data}</script>\n\
         <script type=\"module\">{js}</script>\n</head>\n<body>\n<div id=\"root\"></div>\n</body>\n</html>\n"
    ))
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The zip: index.html and each image under images/.
fn zip(path: &Path, html: &str, files: &BTreeMap<String, PathBuf>) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("writing {}", path.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    // Stored, not compressed: the images are PNG or JPEG already, and the page is about a megabyte
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("index.html", stored)?;
    zip.write_all(html.as_bytes())?;
    for (name, copy) in files {
        zip.start_file(name.as_str(), stored)?;
        zip.write_all(&std::fs::read(copy).with_context(|| format!("reading {}", copy.display()))?)?;
    }
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
