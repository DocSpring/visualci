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
        State::Added => "added",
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
            for (s, word) in [(State::Changed, "changed"), (State::Added, "added"), (State::Removed, "removed")] {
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
            let matches = if total == 1 { "matches its reference" } else { "match their references" };
            println!("visualci verify: {total} {noun} {matches}{also}.");
        }
        return;
    }
    let mut parts = Vec::new();
    for (n, word) in [(changed, "changed"), (added, "added"), (removed, "removed")] {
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

/// A new file that no longer has the bytes the comparison read (the tests wrote it again): its path.
#[derive(Debug)]
pub struct Changed(pub String);

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} changed since the comparison read it", self.0)
    }
}

impl std::error::Error for Changed {}

/// A snapshot's new file, read once and checked against the SHA-256 the comparison recorded, so what's written is
/// what was compared.
///
/// # Errors
/// [`Changed`] when the bytes differ; a symbolic link in the way, or a file that can't be read.
pub(crate) fn read_checked(base: &Path, e: &Snapshot) -> Result<Vec<u8>> {
    let source = e.source.as_deref().ok_or_else(|| anyhow::anyhow!("{} has no new file", e.name))?;
    let path = base.join(source);
    guard(base, &path)?;
    let bytes = std::fs::read(&path).with_context(|| format!("reading {source}"))?;
    // No recorded hash, no write: what's approved must be provably what was compared
    let Some(sha) = &e.source_sha256 else { return Err(Changed(source.to_string()).into()) };
    if *sha != visualci_core::sha256_hex(&bytes) {
        return Err(Changed(source.to_string()).into());
    }
    Ok(bytes)
}

/// Writes `bytes` to `to` inside `base`, never through a symbolic link, always through a new file beside it: with
/// `new` it's linked into place only when nothing is there yet; otherwise it's renamed over `to`, with `to`'s
/// permissions, so a link swapped in meanwhile is replaced, never followed. A failed write leaves no partial file.
///
/// # Errors
/// A symbolic link in the way, a file already there (with `new`), or a write that fails.
pub(crate) fn write(base: &Path, to: &Path, bytes: &[u8], new: bool) -> Result<()> {
    guard(base, to)?;
    let dir = to.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", to.display()))?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temp = dir.join(format!(".{name}.visualci-{}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .with_context(|| format!("writing {}", temp.display()))?;
    let done = (|| -> std::io::Result<()> {
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        if new {
            // A hard link never replaces what's there: the variant number another writer took stays theirs
            std::fs::hard_link(&temp, to)
        } else {
            if let Ok(old) = std::fs::symlink_metadata(to) {
                std::fs::set_permissions(&temp, old.permissions())?;
            }
            std::fs::rename(&temp, to)
        }
    })();
    drop(file);
    std::fs::remove_file(&temp).ok();
    done.with_context(|| format!("writing {}", to.display()))
}

/// Holds Local VisualCI's write lock while references are written, so `visualci review`, `visualci mcp --local` and
/// `visualci verify --update` never write at once. It's in the git directory (`visualci.lock`), or beside the results
/// folder outside git: never inside the results folder, which verify clears. Released when dropped.
///
/// # Errors
/// The lock file can't be made or locked.
pub(crate) fn lock(l: &Layout) -> Result<std::fs::File> {
    let path = match super::find::git(&l.base, &["rev-parse", "--git-path", "visualci.lock"]) {
        Ok(out) => l.base.join(line(out)?),
        Err(_) => {
            let path = l.results.with_extension("lock");
            guard(&l.base, &path)?;
            path
        }
    };
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    file.lock().with_context(|| format!("locking {}", path.display()))?;
    Ok(file)
}

/// Makes one snapshot's new file its reference, or for a removed snapshot, deletes its reference and variants. With
/// `against: git` the file is already in place, so there's only staging. Either way the new file must still have the
/// bytes the comparison read ([`read_checked`]). Returns what to stage ([`stage_exact`]): each path, with the bytes
/// its index entry gets. Nothing is read, written or deleted through a symbolic link.
///
/// # Errors
/// [`Changed`], a symbolic link in the way, or a file that can't be read or written.
pub fn accept(e: &Snapshot, base: &Path, in_place: bool) -> Result<Vec<Staged>> {
    let reference = base.join(&e.reference);
    match (&e.source, in_place) {
        (Some(_), true) => Ok(vec![(reference, Some(read_checked(base, e)?))]),
        (None, true) => Ok(vec![(reference, None)]),
        (Some(_), false) => {
            let bytes = read_checked(base, e)?;
            write(base, &reference, &bytes, false)?;
            Ok(vec![(reference, Some(bytes))])
        }
        (None, false) => {
            remove(base, &reference)?;
            let mut touched = vec![(reference.clone(), None)];
            for (_, variant) in local::variants(&reference) {
                remove(base, &variant)?;
                touched.push((variant, None));
            }
            Ok(touched)
        }
    }
}

/// A path to stage, with the bytes its index entry gets: `None` stages the working tree's file (or its deletion).
pub type Staged = (PathBuf, Option<Vec<u8>>);

/// What staging did: whether git staged everything, and the paths whose working-tree file isn't what was staged
/// (something wrote it again meanwhile).
#[derive(Debug)]
pub struct Staging {
    pub ok: bool,
    pub differs: Vec<String>,
}

/// Stages each path: with bytes, exactly those (`git hash-object -w --stdin --path`, so clean filters such as LFS
/// run, then `git update-index --cacheinfo`), so the index holds what was checked whatever the working tree does
/// meanwhile; without, as `git add -A` finds it (a deletion).
pub fn stage_exact(base: &Path, items: &[Staged]) -> Staging {
    let mut staging = Staging { ok: true, differs: Vec::new() };
    let mut plain = Vec::new();
    for (path, bytes) in items {
        let Some(bytes) = bytes else {
            plain.push(path.clone());
            continue;
        };
        staging.ok &= stage_bytes(base, path, bytes).is_ok();
        if std::fs::read(path).ok().as_deref() != Some(bytes.as_slice()) {
            staging.differs.push(path.strip_prefix(base).unwrap_or(path).display().to_string());
        }
    }
    staging.ok &= plain.is_empty() || stage(base, &plain);
    staging
}

/// What git printed, as UTF-8, without its last newline (and nothing else trimmed: a path may end in a space).
fn line(out: Vec<u8>) -> Result<String> {
    let text = String::from_utf8(out).map_err(|_| anyhow::anyhow!("git printed a path that isn't UTF-8"))?;
    Ok(text.strip_suffix('\n').unwrap_or(&text).to_string())
}

fn stage_bytes(base: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    let rel = path.strip_prefix(base)?;
    let rel = rel.to_str().ok_or_else(|| anyhow::anyhow!("{} isn't UTF-8", rel.display()))?.replace('\\', "/");
    let filter = format!("--path={rel}");
    let oid = super::find::git_with(base, &["hash-object", "-w", "--stdin", &filter], Some(bytes))?;
    let oid = line(oid)?;
    let listed = super::find::git(base, &["ls-files", "-s", "--", &rel])?;
    let mode = if listed.starts_with(b"100755") { "100755" } else { "100644" };
    // --cacheinfo names the path from the repository's root, unlike the commands above (from visualci.yml's folder)
    let prefix = super::find::git(base, &["rev-parse", "--show-prefix"])?;
    let full = format!("{}{rel}", line(prefix)?);
    super::find::git(base, &["update-index", "--add", "--cacheinfo", mode, &oid, &full])?;
    Ok(())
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
    let _lock = lock(l)?;
    let mut touched = Vec::new();
    for e in m.waiting() {
        let in_place = matches!(l.mappings.get(e.mapping), Some(local::Compiled::Git { .. }));
        touched.extend(accept(e, &l.base, in_place)?);
    }
    let n = m.waiting().count();
    let noun = if n == 1 { "reference" } else { "references" };
    let staging = stage_exact(&l.base, &touched);
    for path in &staging.differs {
        eprintln!("visualci: {path} changed again while it was updated: the staged copy is the one compared.");
    }
    if staging.ok {
        println!("Updated and staged {n} {noun}: commit {}.", if n == 1 { "it" } else { "them" });
    } else {
        println!("Updated {n} {noun} (not staged: this isn't a git repository).");
    }
    Ok(())
}

#[cfg(test)]
#[path = "verify_report_tests.rs"]
mod tests;
