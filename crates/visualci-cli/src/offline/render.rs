//! `visualci render <pdf> --out <dir>`: draws each page of a PDF as a PNG on this machine, with the engine and
//! arguments VisualCI's renderer uses (visualci-core's `render_args`), so pages can be compared offline with `visualci
//! diff`. A page matches the server's only when drawn by the same engine, at the same version and dpi.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use visualci_core::render_args;

/// `visualci render`'s arguments (a struct of its own, as `DiffArgs` is in cli.rs).
#[derive(clap::Args)]
pub struct RenderArgs {
    pub pdf: PathBuf,
    /// The folder for the PNGs (created if needed).
    #[arg(long)]
    pub out: PathBuf,
    /// Resolution, 36 to 600 (the server's default is 140).
    #[arg(long, default_value_t = 140)]
    pub dpi: u32,
    /// `mutool` (MuPDF) or `pdfbox` (VisualCI's PDFBox renderer, via PDFBOX_CMD).
    #[arg(long, default_value = "mutool", value_parser = ["mutool", "pdfbox"])]
    pub engine: String,
}

#[derive(Serialize)]
pub struct Rendered {
    pub pdf: PathBuf,
    pub engine: String,
    pub dpi: u32,
    pub pages: Vec<Page>,
}

#[derive(Serialize)]
pub struct Page {
    pub page: u32,
    pub file: PathBuf,
    pub width: u32,
    pub height: u32,
}

/// The engine's program and its arguments, drawing `pdf` into `dir` as `page-<n>.png`.
pub(crate) fn command(engine: &str, dpi: u32, dir: &Path, pdf: &Path) -> Result<(String, Vec<String>)> {
    Ok(match engine {
        "mutool" => ("mutool".into(), render_args::mutool(dpi, dir, pdf)),
        "pdfbox" => {
            let cmd = std::env::var("PDFBOX_CMD").unwrap_or_else(|_| "pdfbox-render".into());
            let mut words = cmd.split_whitespace().map(str::to_string);
            let program = words.next().context("PDFBOX_CMD is empty")?;
            let mut args: Vec<String> = words.collect();
            args.extend(render_args::pdfbox(dpi, dir, pdf));
            (program, args)
        }
        other => bail!("unknown engine {other}: use mutool or pdfbox"),
    })
}

/// Draws every page into `out` as `<pdf's name>-page-<n>.png`, replacing files of those names.
pub fn render(pdf: &Path, out: &Path, dpi: u32, engine: &str) -> Result<Rendered> {
    render_capped(pdf, out, dpi, engine, None)
}

/// As [`render`]; `cap` (for a document from someone untrusted) has MuPDF draw no page side past that many pixels, in
/// bands, a guard that doesn't depend on reading the page sizes right. Only MuPDF takes it: refuse such a document
/// before drawing it with another engine.
pub fn render_capped(pdf: &Path, out: &Path, dpi: u32, engine: &str, cap: Option<u32>) -> Result<Rendered> {
    crate::client::timed_with(
        || drawn(pdf, out, dpi, engine, cap),
        |r| match r {
            Ok(r) => format!("drew {} with {engine}", plural_pages(r.pages.len())),
            Err(_) => format!("tried to draw {} with {engine}", pdf.display()),
        },
    )
}

fn plural_pages(n: usize) -> String {
    format!("{n} {}", if n == 1 { "page" } else { "pages" })
}

fn drawn(pdf: &Path, out: &Path, dpi: u32, engine: &str, cap: Option<u32>) -> Result<Rendered> {
    if !(36..=600).contains(&dpi) {
        bail!("--dpi must be 36 to 600, as on the server");
    }
    if !pdf.is_file() {
        bail!("{} isn't a file", pdf.display());
    }
    // Too many pixels for a page or the document: refused before the engine spends minutes on it, as the renderer
    // does. A PDF whose pages can't be read here is left to the engine, and its time limit.
    let bytes = std::fs::read(pdf).with_context(|| format!("reading {}", pdf.display()))?;
    if let Ok(sizes) = visualci_core::pdf_budget::page_sizes(&bytes) {
        visualci_core::pdf_budget::check(&sizes, dpi)
            .map_err(anyhow::Error::msg)
            .with_context(|| pdf.display().to_string())?;
    }
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    // A folder of its own for the engine, so only this run's pages are picked up.
    let scratch = tempfile::tempdir_in(out).with_context(|| format!("writing in {}", out.display()))?;
    let (program, mut args) = command(engine, dpi, scratch.path(), pdf)?;
    if let Some(side) = cap.filter(|_| engine == "mutool") {
        // With -r, -w and -h are maximums, and -B draws 256 rows at a time; the document stays the last argument
        let at = args.len() - 1;
        let side = side.to_string();
        args.splice(at..at, ["-w".into(), side.clone(), "-h".into(), side, "-B".into(), "256".into()]);
    }
    let output = match limited(Command::new(&program).args(&args)) {
        Ok(Some(output)) => output,
        Ok(None) => bail!(
            "{program} took more than {} seconds to draw {}, so it was stopped",
            TIME_LIMIT.as_secs(),
            pdf.display()
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!("{}", missing(engine, &program)),
        Err(e) => return Err(e).with_context(|| format!("running {program}")),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail: String = stderr.lines().take(12).collect::<Vec<_>>().join("\n");
        bail!("{program} couldn't draw {} ({}):\n{detail}", pdf.display(), output.status);
    }
    let mut drawn: Vec<(u32, PathBuf)> = std::fs::read_dir(scratch.path())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter_map(|p| Some((render_args::page_number(&p)?, p)))
        .collect();
    drawn.sort_by_key(|(n, _)| *n);
    if drawn.is_empty() {
        bail!("{program} drew no pages from {}", pdf.display());
    }
    let stem = pdf.file_stem().and_then(|s| s.to_str()).unwrap_or("page");
    let mut pages = Vec::with_capacity(drawn.len());
    for (page, from) in drawn {
        let file = out.join(format!("{stem}-page-{page}.png"));
        std::fs::rename(&from, &file).with_context(|| format!("writing {}", file.display()))?;
        let (width, height) = image::image_dimensions(&file).with_context(|| format!("reading {}", file.display()))?;
        pages.push(Page { page, file, width, height });
    }
    Ok(Rendered { pdf: pdf.to_path_buf(), engine: engine.to_string(), dpi, pages })
}

/// The most of an engine's output (each of stdout and stderr) that's kept.
const OUTPUT_LIMIT: u64 = 64 * 1024;
/// How long an engine may draw one PDF, as on the server.
const TIME_LIMIT: Duration = Duration::from_secs(300);
/// The memory an engine may map: a malformed PDF can't take the whole machine.
#[cfg(unix)]
const MEMORY_LIMIT: u64 = 4 << 30;

/// Runs the engine with its output collected, under the time limit (`None` when it ran out, and was killed) and, on
/// Unix, the memory limit.
fn limited(cmd: &mut Command) -> std::io::Result<Option<Output>> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setrlimit is async-signal-safe, and only changes the child between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                let limit =
                    libc::rlimit { rlim_cur: MEMORY_LIMIT as libc::rlim_t, rlim_max: MEMORY_LIMIT as libc::rlim_t };
                // macOS doesn't enforce RLIMIT_AS; failing to set it isn't a reason not to draw
                libc::setrlimit(libc::RLIMIT_AS, &raw const limit);
                Ok(())
            });
        }
    }
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(mut pipe) = pipe {
                // At most OUTPUT_LIMIT kept; the rest read and dropped, so the engine never blocks on a full pipe
                std::io::Read::read_to_end(&mut std::io::Read::take(&mut pipe, OUTPUT_LIMIT), &mut out).ok();
                std::io::copy(&mut pipe, &mut std::io::sink()).ok();
            }
            out
        })
    };
    let stdout = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let stderr = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if started.elapsed() > TIME_LIMIT {
            child.kill().ok();
            child.wait().ok();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let (stdout, stderr) = (stdout.join().unwrap_or_default(), stderr.join().unwrap_or_default());
    Ok(status.map(|status| Output { status, stdout, stderr }))
}

/// What to do when the engine isn't installed, in the reader's words, with the install line for their system.
fn missing(engine: &str, program: &str) -> String {
    if engine == "pdfbox" {
        return format!(
            "--engine pdfbox draws pages with VisualCI's PDFBox renderer ({program}), which isn't on this machine. \
             Set PDFBOX_CMD to the command that runs it, or leave out --engine to draw with MuPDF's mutool."
        );
    }
    let install = if cfg!(target_os = "macos") {
        "brew install mupdf"
    } else if cfg!(windows) {
        "download MuPDF from https://mupdf.com/releases and add the folder with mutool.exe to your PATH"
    } else {
        "sudo apt install mupdf-tools   (Fedora: sudo dnf install mupdf; Alpine: apk add mupdf-tools)"
    };
    format!(
        "VisualCI draws PDF pages with MuPDF's mutool, which isn't installed (or isn't on your PATH). Install it:\n  \
         {install}\nthen run this again."
    )
}

/// `visualci render`: draws the pages and prints them as JSON.
///
/// # Errors
/// As [`render`].
pub fn run(args: &RenderArgs) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&render(&args.pdf, &args.out, args.dpi, &args.engine)?)?);
    Ok(())
}
