//! `visualci review` of a run `visualci fetch` brought from CI. A fork's pull request controls everything in such a
//! results folder (its manifest, copies, hashes and states alike), so none of it is shown as fact. Only its new files
//! are taken (a document's `result`, an image's one page), each checked against the hash recorded beside it, and they
//! are compared here, with this checkout's references and variants, by this machine's renderer, into a folder of
//! their own. The screens show that comparison, and approving writes the bytes it read.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use visualci_core::local::manifest::{self, Manifest, Snapshot as Entry, VERSION};
use visualci_core::local::{self, Compiled, Kind, State};

use super::review_api::Run;
use super::verify::find::{self, Found, Origin};
use super::verify::{self, Layout};

/// The folder in the results folder where each review of a fetched run writes this machine's comparison, in a folder
/// of its own that goes when the review ends.
pub const COMPARED: &str = "compared";
/// The most documents a fetched run may have drawn here, and how long its whole comparison may take.
const MAX_DOCUMENTS: usize = 200;
const MAX_TIME: Duration = Duration::from_secs(20 * 60);
/// The largest new file taken from a fetched run.
const MAX_BYTES: u64 = 64 << 20;
/// The most pixels an image taken from a fetched run may have. Its width is within core's limit, and its height is
/// any (a phone's full-page screenshot can be 375 x 71,067).
const MAX_PIXELS: u64 = 80_000_000;

/// How to review a fetched run, for `visualci review` and `visualci report`.
#[derive(clap::Args, Clone, Copy, Debug, Default)]
pub struct Start {
    /// Use a fetched CI run in a checkout that isn't at the run's commit: its new files are compared with the
    /// references here.
    #[arg(long)]
    pub any_commit: bool,
    /// Draw the PDFs of a run from a fork's pull request without asking (anyone may have made them, and they're
    /// drawn on this machine). Without it, a terminal asks, and anything else refuses.
    #[arg(long)]
    pub trust_fork: bool,
}

/// What `visualci fetch` wrote beside the manifest (fetch's `Fetched`), with control characters taken out, and what
/// reviewing it found here.
#[derive(Debug, Default, Deserialize)]
pub struct Fetched {
    pub run: String,
    pub commit: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub event: Option<String>,
    /// Whether the run may have built a fork's branch: anyone may have written its files. True unless fetch recorded
    /// that the provider said the run was this repository's own (`trusted`).
    #[serde(default)]
    pub fork: bool,
    #[serde(default)]
    trusted: bool,
    /// This checkout's commit, when it isn't the run's (allowed with `--any-commit`).
    #[serde(skip)]
    pub head: Option<String>,
    /// The fetched results folder, and each snapshot's new file in it, by name: what approving writes.
    #[serde(skip)]
    pub(crate) results: PathBuf,
    #[serde(skip)]
    pub(crate) copies: HashMap<String, PathBuf>,
    /// This review's own folder of the comparison's copies, removed when the review ends.
    #[serde(skip)]
    compared: Option<tempfile::TempDir>,
}

/// Text from the run with no control characters (no terminal escapes), at most 300 characters.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(300).collect()
}

/// The run `visualci fetch` left in the results folder (its `fetched.json`), if any. `visualci verify` clears it.
///
/// # Errors
/// A `fetched.json` that can't be read, or whose commit isn't a commit hash.
pub fn read(l: &Layout) -> Result<Option<Fetched>> {
    let path = l.results.join(crate::fetch::FETCHED);
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return Ok(None);
    }
    if path.starts_with(&l.base) {
        local::refuse_links(&l.base, &path).map_err(anyhow::Error::msg)?;
    }
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let mut f: Fetched = serde_json::from_str(&text).with_context(|| format!("{}", path.display()))?;
    if f.commit.is_empty() || f.commit.len() > 64 || !f.commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("{}: its commit isn't a commit hash: fetch the run again", path.display());
    }
    f.run = plain(&f.run);
    f.branch = f.branch.as_deref().map(plain);
    f.event = f.event.as_deref().map(plain);
    f.fork |= !f.trusted;
    Ok(Some(f))
}

/// The run as the screens show it, for results fetched from a CI run: CI's commit and branch. Whether this checkout
/// has uncommitted changes stays this checkout's: approving writes over them.
pub(crate) fn ci_run(run: Run, f: &Fetched) -> Run {
    Run { commit: f.commit.clone(), branch: f.branch.clone().unwrap_or_else(|| "CI".into()), ..run }
}

/// Compares a fetched run's new files here, into a folder of this review's own in `<results>/compared`, and points
/// `l` at it. Refuses a results folder git tracks (a pull request could commit one), a checkout that isn't at the
/// run's commit unless `start.any_commit`, any new file that isn't what the run's manifest recorded, a PDF whose pages
/// can't be read or are too many to draw, more than [`MAX_DOCUMENTS`] PDFs or [`MAX_TIME`] in all, and a fork's PDFs
/// unless the person says yes (or `start.trust_fork`).
///
/// # Errors
/// As above, a manifest the mappings refuse, and the comparison's errors.
pub fn compare(l: &mut Layout, f: &mut Fetched, start: Start) -> Result<Manifest> {
    if let Ok(rel) = l.results.strip_prefix(&l.base) {
        let rel = rel.to_string_lossy();
        let tracked = find::git(&l.base, &["ls-files", "--", &rel]).unwrap_or_default();
        if !tracked.is_empty() {
            bail!(
                "git tracks files in {}, so they came from the repository, not from `visualci fetch`: review a CI \
                 run only from results you fetched (`git rm -r --cached {rel}`, then `visualci fetch`)",
                l.results.display()
            );
        }
    }
    let head = super::review_ops::head(l);
    if head.as_deref() != Some(f.commit.as_str()) {
        if !start.any_commit {
            let at = head.as_deref().map_or("no commit", |h| h.get(..12).unwrap_or(h));
            bail!(
                "this checkout is at {at}, but the run built {}: check it out (`git checkout {}`), compare here \
                 instead with `--fresh`, or pass `--any-commit` to review the run's files against these references",
                f.commit.get(..12).unwrap_or(&f.commit),
                f.commit
            );
        }
        f.head.clone_from(&head);
    }
    let ci = Manifest::read(&l.results, &l.mappings).map_err(anyhow::Error::msg)?;
    distinct(&ci)?;
    // Counted from the manifest, before any document is read: a fork's are opened only once the person says so
    let documents =
        ci.snapshots.iter().filter(|e| e.kind == Kind::Pdf && e.result.is_some() && e.state != State::Removed).count();
    if documents > MAX_DOCUMENTS {
        bail!("the run has {documents} new documents; at most {MAX_DOCUMENTS} are drawn here");
    }
    if f.fork && documents > 0 && !start.trust_fork {
        // Only MuPDF is drawn within limits that don't depend on reading the pages right
        if verify::pdf_settings(l).0 != "mutool" {
            let (these, were, them) = new_documents(documents);
            bail!(
                "this run may be from a fork's pull request, so its {these} {were} drawn here: anyone may have made \
                 {them}, and visualci.yml's PDF engine draws without size limits. A person must decide to draw {them} \
                 on this machine: have that person pass `--trust-fork` themselves"
            );
        }
        confirm(documents)?;
    }
    let mut work = Vec::new();
    for e in &ci.snapshots {
        if let Some(item) = take(l, e, head.as_deref())? {
            work.push(item);
        }
    }
    let compared = own_folder(&l.results.join(COMPARED))?;
    let path = compared.path().to_path_buf();
    let mut ctx = verify::compare_ctx(l, &path, true);
    ctx.untrusted = true;
    let mut snapshots = Vec::with_capacity(work.len());
    let began = Instant::now();
    for (i, (found, bytes, copy)) in work.into_iter().enumerate() {
        if began.elapsed() > MAX_TIME {
            bail!("comparing the run here took more than {} minutes, so it was stopped", MAX_TIME.as_secs() / 60);
        }
        let compared = || verify::compare::snapshot_of(&mut ctx, &found, i + 1, bytes);
        snapshots.push(crate::client::timed(|| format!("compared {}", found.reference), compared)?);
        if let Some(copy) = copy {
            f.copies.insert(found.name().to_string(), copy);
        }
    }
    let git_mapped = l.mappings.iter().any(|m| matches!(m, Compiled::Git { .. }));
    let manifest = Manifest {
        version: VERSION,
        passed: snapshots.iter().all(|s| s.state.passes()),
        renderer: ctx.renderer.take(),
        against: head.filter(|_| git_mapped),
        snapshots,
    };
    manifest.check(&l.mappings).map_err(anyhow::Error::msg).context("this machine's comparison")?;
    f.results = std::mem::replace(&mut l.results, path);
    f.compared = Some(compared);
    Ok(manifest)
}

/// Refuses two snapshots whose references are one file on a case-insensitive file system (macOS's, Windows'), and a
/// reference with a part ending in a dot or a space, which Windows drops.
fn distinct(m: &Manifest) -> Result<()> {
    let mut seen = BTreeSet::new();
    for e in &m.snapshots {
        if e.reference.split('/').any(|part| part.ends_with('.') || part.ends_with(' ')) {
            bail!("{}: a part of its path ends in a dot or a space", e.reference);
        }
        if !seen.insert(e.reference.to_lowercase()) {
            bail!("{}: the run names it twice (letter case aside)", e.reference);
        }
    }
    Ok(())
}

/// One snapshot to compare: as the mappings give it, its new file's bytes, and where the run holds them.
type Work = (Found, Option<Vec<u8>>, Option<PathBuf>);

/// What to compare for one of the run's snapshots: the snapshot as the mappings give it, its new file's bytes (none
/// when the run removed it) and where they're held. None when there's nothing to compare: the run says it passed and
/// holds no file for it, or it removed a reference this checkout doesn't have.
fn take(l: &Layout, e: &Entry, head: Option<&str>) -> Result<Option<Work>> {
    if find::kind_of(&e.reference) != Some(e.kind) {
        bail!("{}: the run says it's {:?}, which its extension isn't", e.name, e.kind);
    }
    let origin = match l.mappings.get(e.mapping) {
        Some(Compiled::Git { .. }) => {
            Origin::Git(head.context("a mapping compares with git, but this checkout has no commit")?.to_string())
        }
        _ => Origin::Files,
    };
    let found = |source| Found {
        mapping: e.mapping,
        kind: e.kind,
        reference: e.reference.clone(),
        source,
        origin: origin.clone(),
    };
    if e.state == State::Removed {
        let here = match &origin {
            Origin::Git(commit) => find::show(&l.base, commit, &e.reference).is_ok(),
            Origin::Files => std::fs::symlink_metadata(l.base.join(&e.reference)).is_ok(),
        };
        return Ok(here.then(|| (found(None), None, None)));
    }
    let copy = match e.kind {
        Kind::Pdf => e.result.as_deref(),
        Kind::Image if e.pages.iter().all(|p| p.page == 1) => e.pages.first().and_then(|p| p.new_file.as_deref()),
        Kind::Image => bail!("{}: the run gives an image more than one page", e.name),
    };
    let (Some(copy), Some(sha), Some(source)) = (copy, &e.source_sha256, &e.source) else {
        // A snapshot the run says passed may come without its file: nothing to compare. Its state is the run's word
        // only for leaving it out; with a file, it's compared like any other.
        if e.state.passes() {
            return Ok(None);
        }
        bail!(
            "{}: the run's results don't hold its new file and that file's hash, which this visualci needs. Update \
             visualci in CI, run it again, and fetch that run",
            e.name
        );
    };
    let path = manifest::copy_path(&l.results, copy);
    let bytes = read_copy(&l.results, &path, sha)?;
    match e.kind {
        Kind::Image => fits(&e.name, &bytes)?,
        // Drawn only when its pages can be read, and are few and small enough: the engine's limits are the last guard
        Kind::Pdf => {
            let sizes = visualci_core::pdf_budget::strict_page_sizes(&bytes)
                .map_err(|why| anyhow::anyhow!("{}: its new document's pages can't be read ({why})", e.name))?;
            visualci_core::pdf_budget::check(&sizes, verify::pdf_settings(l).1)
                .map_err(|why| anyhow::anyhow!("{}: {why}", e.name))?;
        }
    }
    Ok(Some((found(Some(source.clone())), Some(bytes), Some(path))))
}

/// A fetched copy's bytes: never through a symbolic link, within the size limit, and only when they're what the run
/// recorded (`sha`).
///
/// # Errors
/// As above, naming the copy.
pub fn read_copy(results: &Path, path: &Path, sha: &str) -> Result<Vec<u8>> {
    local::refuse_links(results, path).map_err(anyhow::Error::msg)?;
    let size = std::fs::symlink_metadata(path).with_context(|| format!("reading {}", path.display()))?.len();
    if size > MAX_BYTES {
        bail!("{} is {size} bytes: more than a fetched file may be ({MAX_BYTES})", path.display());
    }
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if visualci_core::sha256_hex(&bytes) != sha {
        bail!("{} isn't the file the run recorded: fetch the run again", path.display());
    }
    Ok(bytes)
}

/// Refuses an image too large to look at safely, by its header (before it's decoded).
fn fits(name: &str, bytes: &[u8]) -> Result<()> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let (w, h) = reader.into_dimensions().with_context(|| format!("{name}: its new file isn't an image"))?;
    if w > visualci_core::image_hash::MAX_WIDTH || u64::from(w) * u64::from(h) > MAX_PIXELS {
        bail!("{name}: its new image is {w}×{h}, larger than a fetched image may be");
    }
    Ok(())
}

/// Asks the person whether to draw a fork's documents here, in a terminal; refuses anywhere else.
fn confirm(documents: usize) -> Result<()> {
    let terminal = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    ask(documents, terminal, &mut std::io::stdin().lock(), &mut std::io::stderr())
}

/// [`confirm`] with its terminal, for tests: asks on `question`, reads the answer from `answer`.
fn ask(documents: usize, terminal: bool, answer: &mut dyn BufRead, question: &mut dyn Write) -> Result<()> {
    let (these, were, them) = new_documents(documents);
    if !terminal {
        bail!(
            "this run may be from a fork's pull request, so its {these} {were} drawn here: anyone may have made \
             {them}. A person must decide to draw {them} on this machine: run this in a terminal and answer its \
             question, or have that person pass `--trust-fork` themselves"
        );
    }
    write!(question, "This run may be from a fork's pull request. Draw its {these} on this machine? [y/N] ")?;
    question.flush()?;
    let mut line = String::new();
    answer.read_line(&mut line)?;
    if matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(())
    } else {
        bail!("you answered no, so the run's {these} {were} drawn and there's nothing to review")
    }
}

/// `1 new document`, with the words that agree with it: `wasn't`, `it`.
fn new_documents(n: usize) -> (String, &'static str, &'static str) {
    let (noun, were, them) = if n == 1 { ("document", "wasn't", "it") } else { ("documents", "weren't", "them") };
    (format!("{n} new {noun}"), were, them)
}

/// A new folder in `parent` (made if needed, never through a link) for one review's comparison.
fn own_folder(parent: &Path) -> Result<tempfile::TempDir> {
    if std::fs::symlink_metadata(parent).is_ok_and(|m| !m.is_dir()) {
        bail!("{} isn't a folder", parent.display());
    }
    // The results folder's .gitignore covers it
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    tempfile::Builder::new()
        .prefix("review-")
        .tempdir_in(parent)
        .with_context(|| format!("writing in {}", parent.display()))
}

#[cfg(test)]
#[path = "review_fetched_tests.rs"]
mod tests;
