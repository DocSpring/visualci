//! What `visualci verify` prints, and `--update`: each new file is written over its reference, where its mapping
//! keeps it, and staged in git.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use visualci_core::local::manifest::{Manifest, Snapshot};
use visualci_core::local::{self, Kind, State};

use super::Layout;

fn label(state: State) -> &'static str {
    match state {
        State::Changed => "changed",
        State::Added => "new",
        State::Removed => "removed",
        _ => "",
    }
}

fn detail(e: &Snapshot) -> String {
    match (e.kind, e.state, e.pages.first().and_then(|p| p.diff.as_ref())) {
        (Kind::Image, State::Changed, Some(d)) if d.size_changed => {
            format!(" (size changed, now {}x{})", d.width, d.height)
        }
        (Kind::Image, State::Changed, Some(d)) => {
            format!(
                " ({} pixels, {:.2}%)",
                visualci_core::thousands(d.changed_pixels as i64),
                d.changed_fraction * 100.0
            )
        }
        (Kind::Pdf, State::Changed, _) => {
            let pages = |s: State| e.pages.iter().filter(move |p| p.state == s).map(|p| p.page.to_string());
            let mut parts = Vec::new();
            for (s, word) in [(State::Changed, "changed"), (State::Added, "new"), (State::Removed, "removed")] {
                let list: Vec<String> = pages(s).collect();
                if !list.is_empty() {
                    let noun = if list.len() == 1 { "page" } else { "pages" };
                    parts.push(format!("{noun} {} {word}", list.join(", ")));
                }
            }
            if parts.is_empty() { String::new() } else { format!(" ({})", parts.join("; ")) }
        }
        _ => String::new(),
    }
}

/// A path as the reader typed it: relative to the working directory when it's under it.
fn shown(path: &Path) -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    path.strip_prefix(&cwd).unwrap_or(path).display().to_string()
}

/// The summary on stdout: a count, each snapshot that needs approval, and what to do next.
pub fn summary(m: &Manifest, l: &Layout, update: bool) {
    let count = |s: State| m.snapshots.iter().filter(|e| e.state == s).count();
    let (changed, added, removed) = (count(State::Changed), count(State::Added), count(State::Removed));
    let variants = count(State::Variant);
    let total = m.snapshots.len();
    let noun = if total == 1 { "snapshot" } else { "snapshots" };
    if m.passed {
        let also = if variants > 0 { format!(" ({variants} matched a variant)") } else { String::new() };
        if total == 0 {
            println!("visualci verify: no new screenshots or PDFs, so nothing changed.");
        } else {
            println!("visualci verify: {total} {noun} match their references{also}.");
        }
        return;
    }
    let mut parts = Vec::new();
    for (n, word) in [(changed, "changed"), (added, "new"), (removed, "removed")] {
        if n > 0 {
            parts.push(format!("{n} {word}"));
        }
    }
    println!("visualci verify: {total} {noun}, {}", parts.join(", "));
    for e in m.waiting() {
        println!("  {:<8} {}{}", label(e.state), e.name, detail(e));
    }
    many_removed(m, l);
    if !update {
        println!(
            "\nLook at them with `visualci review`, which approves each one, or make them all the references with \
             `visualci verify --update`. The results are in {}.",
            shown(&l.results)
        );
    }
}

/// A warning on stderr for a mapping whose references are mostly gone: usually a `new` that points where the tests
/// didn't write, which `--update` would turn into deleting them all.
fn many_removed(m: &Manifest, l: &Layout) {
    for i in 0..l.mappings.len() {
        let of = |f: &dyn Fn(&Snapshot) -> bool| m.snapshots.iter().filter(|s| s.mapping == i && f(s)).count();
        let (removed, total) = (of(&|s| s.state == State::Removed), of(&|_| true));
        if removed >= 5 && removed * 2 > total {
            eprintln!(
                "visualci: {removed} of the {total} references of local.snapshots[{i}] have no new file. If the tests \
                 didn't run, or write somewhere else now, fix that before `--update`, which deletes them."
            );
        }
    }
}

/// Refuses `path` when it isn't inside `base`, or it or a folder on the way is a symbolic link
/// ([`local::refuse_links`]).
///
/// # Errors
/// Names the link.
pub fn guard(base: &Path, path: &Path) -> Result<()> {
    local::refuse_links(base, path).map_err(anyhow::Error::msg)
}

fn remove(base: &Path, path: &Path) -> Result<()> {
    guard(base, path)?;
    std::fs::remove_file(path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })?;
    Ok(())
}

pub(crate) fn copy(base: &Path, from: &Path, to: &Path) -> Result<()> {
    guard(base, from)?;
    guard(base, to)?;
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::copy(from, to).with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
    Ok(())
}

/// Makes one snapshot's new file its reference, or for a removed snapshot, deletes its reference and variants. With
/// `against: git` the file is already in place, so there's only staging. Returns the paths to stage. Nothing is read,
/// written or deleted through a symbolic link.
///
/// # Errors
/// A symbolic link in the way, or copying a file.
pub fn accept(e: &Snapshot, base: &Path, in_place: bool) -> Result<Vec<PathBuf>> {
    let reference = base.join(&e.reference);
    let mut touched = vec![reference.clone()];
    match (&e.source, in_place) {
        (_, true) => {}
        (Some(source), false) => copy(base, &base.join(source), &reference)?,
        (None, false) => {
            remove(base, &reference)?;
            for (_, variant) in local::variants(&reference) {
                remove(base, &variant)?;
                touched.push(variant);
            }
        }
    }
    Ok(touched)
}

/// `git add -A` on exactly those paths (never as patterns), from `base`; false when that fails (not a git repository,
/// or no git).
pub fn stage(base: &Path, paths: &[PathBuf]) -> bool {
    let mut args: Vec<&std::ffi::OsStr> = vec!["add".as_ref(), "-A".as_ref(), "--".as_ref()];
    args.extend(paths.iter().map(|p| p.as_os_str()));
    super::find::git(base, &args).is_ok()
}

/// Makes every file that needs approval its reference, deletes removed ones, and stages them.
///
/// # Errors
/// A symbolic link in the way, or a file that can't be copied.
pub fn update(m: &Manifest, l: &Layout) -> Result<()> {
    let mut touched = Vec::new();
    for e in m.waiting() {
        let in_place = matches!(l.mappings.get(e.mapping), Some(local::Compiled::Git { .. }));
        touched.extend(accept(e, &l.base, in_place)?);
    }
    let n = m.waiting().count();
    let noun = if n == 1 { "reference" } else { "references" };
    if stage(&l.base, &touched) {
        println!("Updated and staged {n} {noun}: commit them.");
    } else {
        println!("Updated {n} {noun} (not staged: this isn't a git repository).");
    }
    Ok(())
}
