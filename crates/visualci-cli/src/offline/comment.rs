//! `visualci comment`: the pull request comment for `visualci verify`'s results, as the hosted service would post it
//! (`visualci_report::comment`), with its images written beside it. Local VisualCI's GitHub Action posts the
//! Markdown and puts the images where `--images-url` says they'll be served (sc-12046).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Args;
use visualci_core::local::manifest::{Manifest, Snapshot, copy_path};
use visualci_core::local::{Kind, State};
use visualci_report::comment::{Change, MAX_IMAGES, MAX_REMOVED, Stats, Suite, Words, render_with};
use visualci_report::md::join;

/// Local VisualCI's words: the suite's line links the CI run ("run #7"), since there's no VisualCI build, and the last
/// line says how to approve, since there's no service to approve on.
const WORDS: Words<'static> = Words {
    run: "run",
    pending: "waiting for approval",
    footer: "Updated on each push. To approve, check out this branch and run <code>visualci fetch</code> then \
<code>visualci review</code>, or give an agent <code>visualci mcp --local</code>.",
};

/// The comment's file in --out.
pub const COMMENT: &str = "comment.md";
/// The images' folder in --out: what --images-url serves.
pub const IMAGES: &str = "images";
/// A copy bigger than this isn't read for the comment's images: the comment goes without them.
const MAX_SOURCE: u64 = 20 << 20;
/// The most the comment's images weigh together. They're pushed to the repository with its token, so a fork's
/// results never put more than this there.
const MAX_IMAGES_BYTES: usize = 40 << 20;

#[derive(Args, Debug)]
pub struct CommentArgs {
    /// An empty or new folder: the comment's Markdown goes in `comment.md`, and its images in `images/`.
    #[arg(long)]
    pub out: PathBuf,
    /// The https URL `images/` will be served from. Without it the comment has no images.
    #[arg(long)]
    pub images_url: Option<String>,
    /// The project's name in the comment. Default: the repository's folder name.
    #[arg(long)]
    pub project: Option<String>,
    /// The suite's name, when a repository has more than one.
    #[arg(long, default_value = "default")]
    pub name: String,
    /// The CI run's number, shown in the comment.
    #[arg(long, default_value_t = 0)]
    pub number: i32,
    /// Where the run's results and report are, linked from the run's number.
    #[arg(long, default_value = "")]
    pub run_url: String,
    /// The forge's short name for a pull request.
    #[arg(long, default_value = "PR")]
    pub request: String,
}

/// Writes the comment for the results folder visualci.yml names.
///
/// # Errors
/// No visualci.yml or results, a manifest that fails its check, or an --out that has files in it.
pub fn run(args: &CommentArgs) -> Result<()> {
    let layout = super::verify::layout()?;
    let manifest = Manifest::read(&layout.results, &layout.mappings).map_err(anyhow::Error::msg)?;
    let project = match &args.project {
        Some(p) => p.clone(),
        None => layout.base.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
    };
    let body = crate::client::timed(
        || "wrote the comment and its images".into(),
        || write(&layout.results, &manifest, args, &project),
    )?;
    eprintln!("visualci comment: {} ({} bytes)", args.out.join(COMMENT).display(), body.len());
    Ok(())
}

/// The comment's Markdown, written with its images into `args.out`.
pub(crate) fn write(results: &Path, manifest: &Manifest, args: &CommentArgs, project: &str) -> Result<String> {
    if std::fs::read_dir(&args.out).is_ok_and(|mut d| d.next().is_some()) {
        bail!("{} has files in it: give `visualci comment` an empty or new folder", args.out.display());
    }
    std::fs::create_dir_all(args.out.join(IMAGES)).with_context(|| format!("creating {}", args.out.display()))?;
    let mut stats = Stats { total: manifest.snapshots.len(), ..Stats::default() };
    for s in &manifest.snapshots {
        match s.state {
            State::Changed => stats.changed += 1,
            State::Added => stats.added += 1,
            State::Removed => stats.removed += 1,
            _ => stats.unchanged += 1,
        }
    }
    // Changed before added, then by name: the images are for what changed
    let mut changed: Vec<(usize, &Snapshot)> = manifest
        .snapshots
        .iter()
        .enumerate()
        .filter(|(_, s)| matches!(s.state, State::Changed | State::Added))
        .collect();
    changed.sort_by_key(|(_, s)| (s.state != State::Changed, s.name.clone()));
    let mut changes = Vec::new();
    let mut budget = MAX_IMAGES_BYTES;
    for (i, s) in changed.iter().take(MAX_IMAGES) {
        changes.push(change(results, &args.out.join(IMAGES), args.images_url.as_deref(), i + 1, s, &mut budget)?);
    }
    let removed: Vec<String> =
        manifest.snapshots.iter().filter(|s| s.state == State::Removed).map(|s| s.name.clone()).collect();
    let suite = Suite {
        project: project.to_string(),
        name: args.name.clone(),
        number: args.number,
        url: args.run_url.clone(),
        state: "completed".into(),
        // From the snapshots the comment shows, never the manifest's own `passed` (a fork's run wrote it)
        review_state: if manifest.snapshots.iter().all(|s| s.state.passes()) { "auto_approved" } else { "pending" }
            .into(),
        stats,
        error: None,
        more_changes: changed.len().saturating_sub(MAX_IMAGES),
        more_unstable: 0,
        changes,
        more_removed: removed.len().saturating_sub(MAX_REMOVED),
        removed: removed.into_iter().take(MAX_REMOVED).collect(),
        received_nothing: false,
        pr_vs_base: None,
        review: None,
    };
    let body = render_with(&[suite], &args.request, &WORDS);
    std::fs::write(args.out.join(COMMENT), &body)?;
    Ok(body)
}

/// One changed or added snapshot's row, its images written under `images/<NNNN>/` (`n` is its place in the
/// manifest, so the names never come from the manifest's strings). Every image is one this CLI encoded, never a
/// copy's own bytes ([`reencoded`]), and none is written once `budget` bytes are used up.
fn change(
    results: &Path,
    images: &Path,
    url: Option<&str>,
    n: usize,
    s: &Snapshot,
    budget: &mut usize,
) -> Result<Change> {
    let page = s.pages.iter().find(|p| p.state == State::Changed).or_else(|| s.pages.first());
    let mut c = Change {
        name: s.name.clone(),
        state: if s.state == State::Changed { "changed" } else { "added" }.into(),
        kind: if s.kind == Kind::Image { "image" } else { "document" }.into(),
        masked: page.and_then(|p| p.diff.as_ref()).map_or(0, |d| d.masked.len()),
        ..Change::default()
    };
    let (Some(page), Some(url)) = (page, url) else { return Ok(c) };
    let folder = format!("{n:04}");
    let mut put = |stem: &str, ext: &str, bytes: &[u8]| -> Result<Option<String>> {
        let Some(left) = budget.checked_sub(bytes.len()) else { return Ok(None) };
        *budget = left;
        let rel = format!("{folder}/{}-{stem}.{ext}", page.page);
        let path = images.join(&rel);
        std::fs::create_dir_all(path.parent().context("an image's folder")?)?;
        std::fs::write(&path, bytes)?;
        Ok(join(url, &rel))
    };
    let (base, head) = (source(results, page.reference_file.as_deref()), source(results, page.new_file.as_deref()));
    if let Some((bytes, media)) = base.as_deref().and_then(reencoded) {
        c.before = put("before", media_ext(media), &bytes)?;
    }
    if let Some((bytes, media)) = head.as_deref().and_then(reencoded) {
        c.after = put("after", media_ext(media), &bytes)?;
    }
    if page.state != State::Changed {
        return Ok(c);
    }
    let overlay = source(results, page.diff_file.as_deref()).or_else(|| head.clone());
    let regions = page.diff.as_ref().map(|d| d.regions.as_slice()).unwrap_or_default();
    let Some(shown) = overlay.and_then(|o| visualci_report::page(&o, base.as_deref(), head.as_deref(), regions)) else {
        return Ok(c);
    };
    c.boxed = put("boxed", media_ext(shown.boxed.1), &shown.boxed.0)?;
    if let Some((before, after)) = &shown.closeup {
        let b = put("closeup-before", media_ext(before.1), &before.0)?;
        let a = put("closeup-after", media_ext(after.1), &after.0)?;
        c.closeup = b.zip(a);
    }
    (c.moved, c.whole, c.rows) = (shown.moved, shown.whole, shown.rows);
    Ok(c)
}

/// A copy's bytes, unless it's missing, not a plain file, or past [`MAX_SOURCE`].
fn source(results: &Path, file: Option<&str>) -> Option<Vec<u8>> {
    let path = copy_path(results, file?);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    (meta.is_file() && meta.len() <= MAX_SOURCE).then(|| std::fs::read(&path).ok()).flatten()
}

/// A full image as this CLI encodes it (PNG, or JPEG when large), from a copy that decodes within
/// [`visualci_report::images::MAX_PIXELS`]: whatever else a file holds (another format, trailing bytes) is never
/// pushed. None when it won't decode.
fn reencoded(bytes: &[u8]) -> Option<visualci_report::images::Encoded> {
    let (width, height) = visualci_core::image_hash::dimensions(bytes)?;
    if u64::from(width) * u64::from(height) > visualci_report::images::MAX_PIXELS {
        return None;
    }
    let image = visualci_core::image_hash::decode(bytes).ok()?;
    Some(visualci_report::encode::encode(&image))
}

fn media_ext(media: &str) -> &'static str {
    if media == "image/jpeg" { "jpg" } else { "png" }
}
