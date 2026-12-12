//! Comparing each snapshot found with its reference and variants, and writing what a person needs to look at into the
//! results folder: `files/<n>/<page>-new.<ext>`, `<page>-reference.<ext>` and `<page>-diff.png`. A PDF's pages are
//! drawn with MuPDF and kept in the user's cache folder (never the repository's), which later runs reuse.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use visualci_core::local::manifest::{Page, Snapshot};
use visualci_core::local::{self, Accepted, Kind, PageResult, Rules, State};

use super::find::{self, Found, Origin};

/// What a comparison needs from the run.
pub struct Ctx<'a> {
    pub base: &'a Path,
    pub results: &'a Path,
    pub rules: Rules<'a>,
    pub engine: &'a str,
    pub dpi: u32,
    /// The cache folders this run used.
    pub cached: BTreeSet<String>,
    /// What draws PDF pages here (`mutool 1.26.3 140dpi`), once this run has drawn one.
    pub renderer: Option<String>,
    /// Copy every page, not only those that need approval (`visualci review` shows them all).
    pub keep_all: bool,
    /// Documents from someone untrusted (a run fetched from CI): drawn within the engine's own size limits too.
    pub untrusted: bool,
}

/// One accepted file's bytes, with the variant it is.
struct Doc {
    variant: Option<u32>,
    bytes: Vec<u8>,
}

fn read_inside(ctx: &Ctx, rel: &str) -> Result<Vec<u8>> {
    let path = ctx.base.join(rel);
    local::refuse_links(ctx.base, &path).map_err(anyhow::Error::msg)?;
    std::fs::read(&path).with_context(|| format!("reading {rel}"))
}

/// The reference's bytes (none when there's no reference yet) and its variants', from where the mapping keeps them.
fn accepted(ctx: &Ctx, f: &Found) -> Result<Vec<Doc>> {
    let mut docs = Vec::new();
    let reference = match &f.origin {
        Origin::Git(commit) => find::show(ctx.base, commit, &f.reference).ok(),
        Origin::Files => {
            let exists = std::fs::symlink_metadata(ctx.base.join(&f.reference)).is_ok();
            if exists { Some(read_inside(ctx, &f.reference)?) } else { None }
        }
    };
    if let Some(bytes) = reference {
        docs.push(Doc { variant: None, bytes });
    }
    // Variants are read from the reference's folder: never through a link on the way to it
    let folder = ctx.base.join(&f.reference);
    local::refuse_links(ctx.base, folder.parent().unwrap_or(ctx.base)).map_err(anyhow::Error::msg)?;
    for (n, path) in local::variants(&folder) {
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        docs.push(Doc { variant: Some(n), bytes });
    }
    Ok(docs)
}

fn ext(path: &str) -> String {
    path.rsplit_once('.').map_or("png", |(_, e)| e).to_ascii_lowercase()
}

/// Writes a file into the results folder and returns its path there.
fn put(ctx: &Ctx, folder: &str, file: &str, bytes: &[u8]) -> Result<String> {
    let rel = format!("{folder}/{file}");
    let path = ctx.results.join(&rel);
    std::fs::create_dir_all(path.parent().unwrap_or(ctx.results))?;
    std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
    Ok(rel)
}

/// A page's copies, when it needs someone's approval (or always, with `keep_all`). `reference` is what the page
/// matched: a variant, when it matched one.
fn keep(
    ctx: &Ctx,
    folder: &str,
    page: &mut Page,
    new: Option<(&[u8], &str)>,
    reference: Option<(&[u8], &str)>,
    overlay: Option<Vec<u8>>,
) -> Result<()> {
    if page.state.passes() && !ctx.keep_all {
        return Ok(());
    }
    let n = page.page;
    if let Some((bytes, ext)) = new {
        page.new_file = Some(put(ctx, folder, &format!("{n}-new.{ext}"), bytes)?);
    }
    if let Some((bytes, ext)) = reference {
        page.reference_file = Some(put(ctx, folder, &format!("{n}-reference.{ext}"), bytes)?);
    }
    if let Some(png) = overlay {
        page.diff_file = Some(put(ctx, folder, &format!("{n}-diff.png"), &png)?);
    }
    Ok(())
}

fn page_of(n: u32, r: PageResult) -> Page {
    Page {
        page: n,
        state: r.state,
        variant: r.variant,
        reference_file: None,
        new_file: None,
        diff_file: None,
        diff: r.diff,
    }
}

fn removed(n: u32) -> Page {
    page_of(n, PageResult { state: State::Removed, variant: None, diff: None })
}

fn compare_image(ctx: &Ctx, f: &Found, folder: &str, docs: &[Doc], head: Option<&[u8]>) -> Result<Vec<Page>> {
    let ref_ext = ext(&f.reference);
    let first = docs.first().filter(|d| d.variant.is_none());
    let (Some(source), Some(head)) = (&f.source, head) else {
        let mut page = removed(1);
        keep(ctx, folder, &mut page, None, first.map(|d| (d.bytes.as_slice(), ref_ext.as_str())), None)?;
        return Ok(vec![page]);
    };
    let accepted: Vec<Accepted> = docs.iter().map(|d| Accepted { variant: d.variant, bytes: &d.bytes }).collect();
    let name = f.name();
    let (result, overlay) = local::compare_page(
        head,
        &accepted,
        ctx.rules.options(name, Kind::Image),
        &ctx.rules.mask(name),
        Some(ctx.rules.screenshot_max_changed(name)),
    )
    .map_err(anyhow::Error::msg)
    .with_context(|| name.to_string())?;
    let matched = docs.iter().find(|d| d.variant == result.variant).or(first);
    let mut page = page_of(1, result);
    let reference = matched.map(|d| (d.bytes.as_slice(), ref_ext.as_str()));
    keep(ctx, folder, &mut page, Some((head, &ext(source))), reference, overlay)?;
    Ok(vec![page])
}

/// Where drawn PDF pages are cached: `VISUALCI_CACHE_DIR`, else the user's cache folder (`XDG_CACHE_HOME` or
/// `~/.cache`, `~/Library/Caches` on macOS, `%LOCALAPPDATA%` on Windows), under `visualci/renders`. Outside every
/// repository, so neither a commit nor a downloaded artifact can plant pages in it.
pub fn cache_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("VISUALCI_CACHE_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(".cache")))
    };
    base.map(|b| b.join("visualci").join("renders"))
}

/// The cache folder's name for a PDF: its SHA-256 and what draws it, so a new MuPDF or dpi draws again.
fn cache_key(bytes: &[u8], renderer: &str) -> String {
    let renderer: String =
        renderer.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '-' }).collect();
    format!("{}-{renderer}", &visualci_core::sha256_hex(bytes)[..32])
}

fn read_pages(dir: &Path) -> Result<Vec<Vec<u8>>> {
    let mut found: Vec<(u32, PathBuf)> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.strip_prefix("page-")?.parse().ok()?, p)))
        .collect();
    found.sort();
    found.into_iter().map(|(_, p)| std::fs::read(&p).with_context(|| format!("reading {}", p.display()))).collect()
}

/// A PDF's pages, drawn once per content and renderer: `<cache>/<key>/page-<n>.png`, with `done` written last.
fn pages(ctx: &mut Ctx, bytes: &[u8]) -> Result<Vec<Vec<u8>>> {
    let renderer = ctx.renderer.get_or_insert_with(|| super::renderer(ctx.engine, ctx.dpi)).clone();
    let key = cache_key(bytes, &renderer);
    let dir = cache_root().map(|root| root.join(&key));
    if let Some(dir) = &dir
        && std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
        && std::fs::symlink_metadata(dir.join("done")).is_ok_and(|m| m.is_file())
    {
        ctx.cached.insert(key);
        std::fs::write(dir.join("done"), "").ok();
        return read_pages(dir);
    }
    let scratch = tempfile::tempdir().context("creating a folder for a PDF")?;
    let pdf = scratch.path().join("document.pdf");
    std::fs::write(&pdf, bytes)?;
    let drawn =
        super::super::render::render_capped(&pdf, &scratch.path().join("pages"), ctx.dpi, ctx.engine, cap(ctx, bytes))?;
    let out: Vec<Vec<u8>> = drawn.pages.iter().map(|p| std::fs::read(&p.file)).collect::<std::io::Result<_>>()?;
    if let Some(dir) = dir {
        // A cache that can't be written is only slower
        let stored = (|| -> std::io::Result<()> {
            if std::fs::symlink_metadata(&dir).is_ok() {
                std::fs::remove_dir_all(&dir)?;
            }
            std::fs::create_dir_all(&dir)?;
            for (p, png) in drawn.pages.iter().zip(&out) {
                std::fs::write(dir.join(format!("page-{}.png", p.page)), png)?;
            }
            std::fs::write(dir.join("done"), "")
        })();
        if stored.is_ok() {
            ctx.cached.insert(key);
        }
    }
    Ok(out)
}

/// For an untrusted run, the longest side any page of `bytes` has at the run's resolution, plus 2%: what MuPDF may
/// draw. A fetched document's pages were read strictly before it got here.
fn cap(ctx: &Ctx, bytes: &[u8]) -> Option<u32> {
    if !ctx.untrusted {
        return None;
    }
    let sizes = visualci_core::pdf_budget::page_sizes(bytes).ok()?;
    let longest = sizes.iter().map(|(w, h)| w.max(*h)).fold(0.0, f64::max);
    let pixels = (longest * f64::from(ctx.dpi) / 72.0 * 1.02).ceil();
    (pixels >= 1.0).then(|| pixels.min(f64::from(u32::MAX)) as u32)
}

fn compare_pdf(ctx: &mut Ctx, f: &Found, folder: &str, docs: &[Doc], head: Option<&[u8]>) -> Result<Vec<Page>> {
    // The same bytes as the reference: unchanged, with nothing to draw (unless every page is to be shown)
    if let (Some(head), Some(first)) = (&head, docs.first())
        && !ctx.keep_all
        && first.variant.is_none()
        && *head == first.bytes
    {
        return Ok(vec![]);
    }
    let mut drawn: Vec<(Option<u32>, Vec<Vec<u8>>)> = Vec::new();
    for d in docs {
        drawn.push((d.variant, pages(ctx, &d.bytes)?));
    }
    let reference_pages = drawn.first().filter(|(v, _)| v.is_none()).map(|(_, p)| p.clone()).unwrap_or_default();
    let new_pages = match &head {
        Some(bytes) => pages(ctx, bytes)?,
        None => Vec::new(),
    };
    let name = f.name();
    let (options, mask, max_changed) =
        (ctx.rules.options(name, Kind::Pdf), ctx.rules.mask(name), ctx.rules.max_changed(name));
    // `pages` (sc-12360): a page outside the selection on both sides isn't compared, as hosted
    let selection = ctx.rules.pages(name);
    let left_out = |i: usize| {
        selection.as_ref().is_some_and(|p| !p.selects(i, new_pages.len()) && !p.selects(i, reference_pages.len()))
    };
    let mut out = Vec::new();
    for (i, new) in new_pages.iter().enumerate() {
        if left_out(i) {
            let same = reference_pages.get(i).is_some_and(|r| r == new);
            let state = if same { State::Unchanged } else { State::NotCompared };
            let mut page = page_of(i as u32 + 1, PageResult { state, variant: None, diff: None });
            keep(
                ctx,
                folder,
                &mut page,
                Some((new, "png")),
                reference_pages.get(i).map(|b| (b.as_slice(), "png")),
                None,
            )?;
            out.push(page);
            continue;
        }
        let accepted: Vec<Accepted> =
            drawn.iter().filter_map(|(v, p)| p.get(i).map(|bytes| Accepted { variant: *v, bytes })).collect();
        let (result, overlay) = local::compare_page(new, &accepted, options, &mask, max_changed)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("{name} page {}", i + 1))?;
        let matched = drawn.iter().find(|(v, _)| *v == result.variant).and_then(|(_, p)| p.get(i));
        let mut page = page_of(i as u32 + 1, result);
        let reference = matched.or(reference_pages.get(i)).map(|b| (b.as_slice(), "png"));
        keep(ctx, folder, &mut page, Some((new, "png")), reference, overlay)?;
        out.push(page);
    }
    for (i, bytes) in reference_pages.iter().enumerate().skip(new_pages.len()) {
        let mut page = removed(i as u32 + 1);
        if left_out(i) {
            page.state = State::NotCompared;
        }
        keep(ctx, folder, &mut page, None, Some((bytes, "png")), None)?;
        out.push(page);
    }
    Ok(out)
}

/// Compares one snapshot; `n` numbers its folder of copies.
///
/// # Errors
/// A file that can't be read or written, an image that doesn't decode, or a PDF that can't be drawn.
pub fn snapshot(ctx: &mut Ctx, f: &Found, n: usize) -> Result<Snapshot> {
    // The new file is read once: what's compared, and what its hash says approving may write
    let head = f.source.as_deref().map(|source| read_inside(ctx, source)).transpose()?;
    snapshot_of(ctx, f, n, head)
}

/// Compares one snapshot whose new file is `head` (none when it was removed), read from elsewhere: a results folder
/// fetched from CI.
///
/// # Errors
/// As [`snapshot`].
pub fn snapshot_of(ctx: &mut Ctx, f: &Found, n: usize, head: Option<Vec<u8>>) -> Result<Snapshot> {
    let folder = format!("files/{n:04}");
    let docs = accepted(ctx, f)?;
    let pages = match f.kind {
        Kind::Image => compare_image(ctx, f, &folder, &docs, head.as_deref())?,
        Kind::Pdf => compare_pdf(ctx, f, &folder, &docs, head.as_deref())?,
    };
    let state = if f.source.is_none() {
        State::Removed
    } else if docs.is_empty() {
        State::Added
    } else {
        local::snapshot_state(&pages.iter().map(|p| p.state).collect::<Vec<_>>())
    };
    // A document to approve: the file itself too, so a results folder fetched from CI can be approved
    let result = match &head {
        Some(bytes) if f.kind == Kind::Pdf && (!state.passes() || ctx.keep_all) => {
            Some(put(ctx, &folder, "new.pdf", bytes)?)
        }
        _ => None,
    };
    Ok(Snapshot {
        name: f.name().to_string(),
        kind: f.kind,
        state,
        mapping: f.mapping,
        reference: f.reference.clone(),
        source: f.source.clone(),
        source_sha256: head.as_deref().map(visualci_core::sha256_hex),
        result,
        pages,
    })
}
