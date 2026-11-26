//! `visualci`: VisualCI's command-line client.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use visualci_core::diff::{DiffOptions, diff};
use visualci_core::pdf::{self, Method};

#[derive(Parser)]
#[command(name = "visualci", version, about = "Visual regression testing for documents, browsers and apps")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the fingerprint of each PDF or image as JSON.
    Fingerprint { files: Vec<PathBuf> },
    /// Compare two images and print the result as JSON.
    Diff {
        base: PathBuf,
        head: PathBuf,
        /// 0 for exact; otherwise a perceptual colour threshold (0..1).
        #[arg(long, default_value_t = 0.0)]
        threshold: f64,
        /// Don't count anti-aliased pixels (perceptual mode).
        #[arg(long)]
        ignore_anti_aliasing: bool,
        /// Write an overlay image (changes in red) here.
        #[arg(long)]
        overlay: Option<PathBuf>,
    },
    /// Check that PDF fingerprints are stable: compare the PDFs with the same name in two directories (two runs of
    /// the same tests). Exits non-zero when any fingerprint differs.
    CompareRuns { first: PathBuf, second: PathBuf },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Fingerprint { files } => {
            for file in files {
                let value = fingerprint(&file)?;
                println!("{}", serde_json::to_string(&serde_json::json!({ "file": file, "fingerprint": value }))?);
            }
        }
        Command::Diff { base, head, threshold, ignore_anti_aliasing, overlay } => {
            let base = image::open(&base).with_context(|| format!("reading {}", base.display()))?.to_rgba8();
            let head = image::open(&head).with_context(|| format!("reading {}", head.display()))?.to_rgba8();
            let (result, overlay_image) = diff(&base, &head, DiffOptions { threshold, ignore_anti_aliasing });
            if let Some(path) = overlay {
                overlay_image.save(&path).with_context(|| format!("writing {}", path.display()))?;
            }
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::CompareRuns { first, second } => {
            if !compare_runs(&first, &second)? {
                std::process::exit(1);
            }
        }
    }
    Ok(())
}

fn fingerprint(file: &Path) -> Result<serde_json::Value> {
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    if bytes.starts_with(b"%PDF") {
        Ok(serde_json::to_value(pdf::fingerprint_bytes(&bytes))?)
    } else {
        Ok(serde_json::json!({ "image": visualci_core::image_hash::fingerprint_bytes(&bytes)? }))
    }
}

fn pdfs_in(dir: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            out.insert(path.file_name().unwrap().to_string_lossy().into_owned(), path);
        }
    }
    Ok(out)
}

fn compare_runs(first: &Path, second: &Path) -> Result<bool> {
    let a = pdfs_in(first)?;
    let b = pdfs_in(second)?;
    let (mut same_bytes, mut same_drawn, mut differ, mut unparsed) = (0, 0, Vec::new(), Vec::new());
    for (name, path_a) in &a {
        let Some(path_b) = b.get(name) else {
            println!("only in {}: {name}", first.display());
            continue;
        };
        let fa = pdf::fingerprint_file(path_a)?;
        let fb = pdf::fingerprint_file(path_b)?;
        if fa.method == Method::Bytes || fb.method == Method::Bytes {
            unparsed.push(format!("{name}: {}", fa.error.or(fb.error).unwrap_or_default()));
        }
        if fa.bytes_sha256 == fb.bytes_sha256 {
            same_bytes += 1;
        } else if fa.document == fb.document {
            same_drawn += 1;
        } else {
            let pages: Vec<String> = fa
                .pages
                .iter()
                .zip(&fb.pages)
                .enumerate()
                .filter(|(_, (x, y))| x != y)
                .map(|(i, _)| (i + 1).to_string())
                .collect();
            differ.push(format!(
                "{name}: pages {} vs {}, differing pages [{}]",
                fa.pages.len(),
                fb.pages.len(),
                pages.join(", ")
            ));
        }
    }
    for name in b.keys().filter(|n| !a.contains_key(*n)) {
        println!("only in {}: {name}", second.display());
    }
    println!("PDFs in both runs: {}", same_bytes + same_drawn + differ.len());
    println!("  identical bytes:                   {same_bytes}");
    println!("  different bytes, same fingerprint: {same_drawn}");
    println!("  different fingerprint:             {}", differ.len());
    for line in &differ {
        println!("    {line}");
    }
    if !unparsed.is_empty() {
        println!("  parsed as bytes only (fingerprint = file hash): {}", unparsed.len());
        for line in &unparsed {
            println!("    {line}");
        }
    }
    Ok(differ.is_empty())
}
