//! `visualci render <pdf> --out <dir>`: draws each page of a PDF as a PNG on this machine, with the engine and
//! arguments VisualCI's renderer uses (visualci-core's `render_args`), so pages can be compared offline with `visualci
//! diff`. A page matches the server's only when drawn by the same engine, at the same version and dpi.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use visualci_core::render_args;

/// `visualci render`'s arguments (a struct of its own, as `DiffArgs` is in main.rs).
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
    if !(36..=600).contains(&dpi) {
        bail!("--dpi must be 36 to 600, as on the server");
    }
    if !pdf.is_file() {
        bail!("{} isn't a file", pdf.display());
    }
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    // A folder of its own for the engine, so only this run's pages are picked up.
    let scratch = tempfile::tempdir_in(out).with_context(|| format!("writing in {}", out.display()))?;
    let (program, args) = command(engine, dpi, scratch.path(), pdf)?;
    let output = match Command::new(&program).args(&args).output() {
        Ok(output) => output,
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
        "visualci render draws pages with MuPDF's mutool, which isn't installed (or isn't on your PATH). Install it:\n  \
         {install}\nthen run this again."
    )
}
