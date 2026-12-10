//! `visualci compare` and `fingerprint`: two runs' PDFs page by page, without the service, and the helpers they share.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::json;
use visualci_core::diff::{DiffOptions, diff};
use visualci_core::pdf::{self, Method};

use crate::cli::DiffArgs;

/// `visualci diff`: exits 0 when the images are the same, 1 when they differ (as `diff` and `cmp` do), 2 on an error.
pub(crate) fn diff_images(DiffArgs { base, head, threshold, ignore_anti_aliasing, overlay }: DiffArgs) -> Result<()> {
    let base = image::open(&base).with_context(|| format!("reading {}", base.display()))?.to_rgba8();
    let head = image::open(&head).with_context(|| format!("reading {}", head.display()))?.to_rgba8();
    let (result, overlay_image) = crate::client::timed(
        || format!("compared {}x{} pixels", head.width(), head.height()),
        || diff(&base, &head, DiffOptions { threshold, ignore_anti_aliasing }),
    );
    if let Some(path) = overlay {
        overlay_image.save(&path).with_context(|| format!("writing {}", path.display()))?;
    }
    println!("{}", serde_json::to_string_pretty(&result)?);
    // Exits 0 when the images are the same, 1 when they differ (as `diff` and `cmp` do), 2 on an error.
    if !result.is_identical() {
        std::process::exit(1);
    }
    Ok(())
}

pub(crate) fn fingerprint(file: &Path) -> Result<serde_json::Value> {
    crate::client::timed(|| format!("fingerprinted {}", file.display()), || fingerprint_of(file))
}

fn fingerprint_of(file: &Path) -> Result<serde_json::Value> {
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    if bytes.starts_with(b"%PDF") {
        Ok(serde_json::to_value(pdf::fingerprint_bytes(&bytes))?)
    } else {
        Ok(json!({ "image": visualci_core::image_hash::fingerprint_bytes(&bytes)? }))
    }
}

pub(crate) fn pdfs_in(dir: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            out.insert(path.file_name().unwrap_or_default().to_string_lossy().into_owned(), path);
        }
    }
    Ok(out)
}

pub(crate) fn compare_runs(first: &Path, second: &Path) -> Result<bool> {
    let a = pdfs_in(first)?;
    let b = pdfs_in(second)?;
    let (mut same_bytes, mut same_drawn, mut differ, mut fonts_only, mut unparsed) =
        (0, 0, Vec::new(), Vec::new(), Vec::new());
    for (name, path_a) in &a {
        let Some(path_b) = b.get(name) else {
            println!("only in {}: {name}", first.display());
            continue;
        };
        let (fa, fb) = crate::client::timed(
            || format!("fingerprinted both runs' {name}"),
            || -> Result<_> { Ok((pdf::fingerprint_file(path_a)?, pdf::fingerprint_file(path_b)?)) },
        )?;
        if fa.method == Method::Bytes || fb.method == Method::Bytes {
            unparsed.push(format!("{name}: {}", fa.error.or(fb.error).unwrap_or_default()));
        }
        if fa.bytes_sha256 == fb.bytes_sha256 {
            same_bytes += 1;
        } else if fa.document == fb.document {
            same_drawn += 1;
        } else if fonts_differ_only(path_a, path_b) {
            fonts_only.push(name.clone());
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
    println!("PDFs in both runs: {}", same_bytes + same_drawn + fonts_only.len() + differ.len());
    println!("  identical bytes:                   {same_bytes}");
    println!("  different bytes, same fingerprint: {same_drawn}");
    if !fonts_only.is_empty() {
        println!("  same drawing, embedded fonts differ: {}", fonts_only.len());
        for name in &fonts_only {
            println!("    {name}");
        }
        println!(
            "    These draw the same, but their embedded font programs differ: usually a time the font subsetter \
             stamps into each font. Set SOURCE_DATE_EPOCH (for example SOURCE_DATE_EPOCH=0) when generating them so \
             the fonts are the same every run; otherwise each run uploads and renders them again."
        );
    }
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
    Ok(differ.is_empty() && fonts_only.is_empty())
}

/// Whether two PDFs with different fingerprints draw the same and differ only in their embedded font programs.
pub(crate) fn fonts_differ_only(a: &Path, b: &Path) -> bool {
    let without = |p: &Path| std::fs::read(p).ok().and_then(|bytes| pdf::fingerprint_without_font_programs(&bytes));
    matches!((without(a), without(b)), (Some(x), Some(y)) if x == y)
}

/// The longest start of `text` that fits in `max` bytes, cut at a character boundary.
pub(crate) fn truncate_bytes(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::truncate_bytes;

    #[test]
    fn a_long_message_is_cut_at_a_character() {
        assert_eq!(truncate_bytes("héllo", 2), "h");
        assert_eq!(truncate_bytes("héllo", 3), "hé");
        assert_eq!(truncate_bytes("hi", 10), "hi");
    }
}
