//! Running a test suite more than once to find its unstable snapshots (sc-10697): `visualci test --runs N` and
//! `visualci stability`. Each run's snapshots are captured instead of sent: every `visualci snapshot`, `upload` and
//! `fail` the tests run (the client libraries call the CLI) writes them to the run's own folder ([`CAPTURE_ENV`]),
//! and visualci.yml's `uploads` are moved there after the run, so the next run starts from an empty output folder and
//! a file left from the last can't make it look the same. Then the runs are compared the way the server compares:
//! images by their pixels, PDFs by what they draw (not their timestamps or IDs), text after the snapshot's ignore rules.
//! A snapshot whose content differs between runs, or that only some runs made, is unstable.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use visualci_core::snapshot_text::{Format, IgnoreRules};

use crate::client::{self, Snapshot};

/// Set in a run's environment: the folder its snapshots are written to instead of sent.
pub const CAPTURE_ENV: &str = "VISUALCI_CAPTURE_DIR";

/// The most runs `--runs` takes: each is a whole run of the test suite.
pub const MAX_RUNS: u32 = 5;

/// The folder this process captures snapshots into, when a run of `--runs` started it.
pub fn capture_dir() -> Option<PathBuf> {
    std::env::var_os(CAPTURE_ENV).filter(|d| !d.is_empty()).map(PathBuf::from)
}

/// One captured snapshot: its fields, and where its bytes were copied.
#[derive(Serialize, Deserialize)]
struct Captured {
    name: String,
    platform: String,
    /// The file the test wrote (shown in messages); its bytes are at `copy`.
    path: PathBuf,
    copy: Option<PathBuf>,
    content: bool,
    threshold: Option<f64>,
    engine: Option<String>,
    format: Option<String>,
    ignore: Option<serde_json::Value>,
    error: Option<String>,
    kind: Option<String>,
}

/// Write snapshots into a run's folder: each one's bytes copied under their SHA-256, and a line in `snapshots.jsonl`.
/// Test workers capture at once, so each line is one append.
///
/// # Errors
/// When a file can't be read or the folder written.
pub fn capture(dir: &Path, snapshots: &[Snapshot]) -> Result<()> {
    let files = dir.join("files");
    std::fs::create_dir_all(&files).with_context(|| format!("creating {}", files.display()))?;
    let mut lines = String::new();
    for s in snapshots {
        let copy = if s.error.is_some() {
            None
        } else {
            let bytes = match &s.content {
                Some(c) => c.clone(),
                None => std::fs::read(&s.path).with_context(|| format!("reading {}", s.path.display()))?,
            };
            // The extension stays: a file's kind and text format go by it, as when it's sent
            let mut copy = files.join(visualci_core::sha256_hex(&bytes));
            if let Some(ext) = s.path.extension().filter(|_| s.content.is_none()) {
                copy.set_extension(ext);
            }
            if !copy.exists() {
                std::fs::write(&copy, &bytes).with_context(|| format!("writing {}", copy.display()))?;
            }
            Some(copy)
        };
        let line = Captured {
            name: s.name.clone(),
            platform: s.platform.clone(),
            path: s.path.clone(),
            copy,
            content: s.content.is_some(),
            threshold: s.threshold,
            engine: s.engine.clone(),
            format: s.format.clone(),
            ignore: s.ignore.clone(),
            error: s.error.clone(),
            kind: s.kind.clone(),
        };
        lines.push_str(&serde_json::to_string(&line)?);
        lines.push('\n');
    }
    let list = dir.join("snapshots.jsonl");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&list)
        .with_context(|| format!("writing {}", list.display()))?;
    file.write_all(lines.as_bytes()).with_context(|| format!("writing {}", list.display()))?;
    Ok(())
}

/// The snapshots a run captured, the last of each name and platform kept, pointing at their copies.
///
/// # Errors
/// When the list can't be read.
pub fn captured(dir: &Path) -> Result<Vec<Snapshot>> {
    let list = dir.join("snapshots.jsonl");
    let text = match std::fs::read_to_string(&list) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", list.display())),
    };
    let mut out: Vec<Snapshot> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let c: Captured = serde_json::from_str(line).with_context(|| format!("reading {}", list.display()))?;
        let content = match (&c.copy, c.content) {
            (Some(copy), true) => Some(std::fs::read(copy).with_context(|| format!("reading {}", copy.display()))?),
            _ => None,
        };
        let s = Snapshot {
            name: c.name,
            platform: c.platform,
            path: if content.is_some() { c.path } else { c.copy.unwrap_or(c.path) },
            threshold: c.threshold,
            engine: c.engine,
            format: c.format,
            content,
            ignore: c.ignore,
            meta: None,
            error: c.error,
            kind: c.kind,
        };
        out.retain(|o| (&o.name, &o.platform) != (&s.name, &s.platform));
        out.push(s);
    }
    Ok(out)
}

/// What a snapshot's content is, as the server tells versions apart: an image's pixel fingerprint, a PDF's drawn
/// fingerprint (its timestamps, IDs and metadata left out), text after its format's normalizing and its own ignore
/// rules, and a failure's being a failure (its message may name times or addresses).
///
/// # Errors
/// When its file can't be read or isn't a readable image.
pub fn content_key(s: &Snapshot) -> Result<String> {
    if s.error.is_some() {
        return Ok("failed".to_string());
    }
    let bytes = match &s.content {
        Some(c) => c.clone(),
        None => std::fs::read(&s.path).with_context(|| format!("reading {}", s.path.display()))?,
    };
    let kind = if s.content.is_some() { "text" } else { client::classify(&s.path, &bytes)?.0 };
    Ok(match kind {
        "document" => format!("pdf:{}", visualci_core::pdf::fingerprint_bytes(&bytes).document),
        "image" => format!(
            "image:{}",
            visualci_core::image_hash::fingerprint_bytes(&bytes)
                .with_context(|| format!("reading {} as an image", s.path.display()))?
        ),
        _ => {
            let name = s.path.file_name().and_then(|n| n.to_str());
            let format = Format::detect(s.format.as_deref(), None, if s.content.is_some() { None } else { name });
            let rules: IgnoreRules = s.ignore.clone().map(serde_json::from_value).transpose()?.unwrap_or_default();
            let rules = rules.compile().map_err(|e| anyhow::anyhow!("{}: ignore: {e}", s.name))?;
            let text = visualci_core::snapshot_text::normalize(format, &String::from_utf8_lossy(&bytes), &rules).text;
            format!("text:{}", visualci_core::sha256_hex(text.as_bytes()))
        }
    })
}

/// The snapshots, by name and platform, whose content differs between the runs or that only some runs made, sorted.
///
/// # Errors
/// When a snapshot's content can't be read ([`content_key`]).
pub fn unstable(runs: &[Vec<Snapshot>]) -> Result<Vec<(String, String)>> {
    let mut seen: std::collections::BTreeMap<(String, String), Vec<String>> = std::collections::BTreeMap::new();
    for (i, run) in runs.iter().enumerate() {
        let keys = client::par_map(run, content_key)?;
        for (s, key) in run.iter().zip(keys) {
            let versions = seen.entry((s.name.clone(), s.platform.clone())).or_default();
            versions.resize(i, String::new());
            versions.push(key);
        }
    }
    Ok(seen
        .into_iter()
        .filter(|(_, versions)| {
            versions.len() < runs.len() || versions.iter().any(|v| v.is_empty() || *v != versions[0])
        })
        .map(|(key, _)| key)
        .collect())
}

/// The last run's snapshots that came out differently between runs, by name (normalized, as sent) and platform: each is
/// sent marked `unstable` (sc-10697). Set once, after the runs.
static UNSTABLE: std::sync::OnceLock<std::collections::HashSet<(String, String)>> = std::sync::OnceLock::new();

/// Remember the runs' unstable snapshots, by the names they're sent under, for [`mark_unstable`].
pub fn remember_unstable(unstable: &[(String, String)]) {
    let names = unstable.iter().map(|(n, p)| (visualci_core::snapshot_name::normalize(n).into_owned(), p.clone()));
    let _ = UNSTABLE.set(names.collect());
}

/// Whether any snapshot is to be sent marked unstable: each must reach the server, so nothing is left out by groups.
pub fn any_unstable() -> bool {
    UNSTABLE.get().is_some_and(|u| !u.is_empty())
}

/// Add `unstable: true` to the registrations of the snapshots the runs found unstable.
pub fn mark_unstable(params: &mut [serde_json::Value], snapshots: &[Snapshot]) {
    if let Some(unstable) = UNSTABLE.get() {
        mark(unstable, params, snapshots);
    }
}

/// [`mark_unstable`] with these unstable snapshots.
fn mark(
    unstable: &std::collections::HashSet<(String, String)>,
    params: &mut [serde_json::Value],
    snapshots: &[Snapshot],
) {
    for (p, s) in params.iter_mut().zip(snapshots) {
        if unstable.contains(&(s.name.clone(), s.platform.clone())) {
            p["unstable"] = true.into();
        }
    }
}

/// How the runs went: the first failing exit status (else 0), the last run's snapshots (each run's are kept in
/// `dir`), and the unstable ones.
pub struct Runs {
    pub status: i32,
    pub last: Vec<Snapshot>,
    pub unstable: Vec<(String, String)>,
    pub dir: PathBuf,
}

/// Run the tests `runs` times, each capturing into its own folder ([`CAPTURE_ENV`]): `run` runs the command with
/// that folder in its environment and gives its exit status; `uploads` lists visualci.yml's `uploads` as they are on
/// disk (for `--upload`), moved into the run's folder after every run but the last (and, before the first, any left
/// from before).
///
/// # Errors
/// When the command can't be run, or a snapshot captured or read.
pub fn run_all(
    runs: u32,
    run: impl Fn(&Path) -> Result<i32>,
    uploads: Option<&dyn Fn() -> Result<Vec<Snapshot>>>,
) -> Result<Runs> {
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("visualci-runs-{}-{}-{call}", std::process::id(), unix_seconds()));
    eprintln!(
        "visualci: running the tests {runs} times, so this takes about {runs}x as long; each run is kept in {}",
        dir.display()
    );
    // Only files that are there: an output folder the tests haven't made yet is listed as itself
    let uploads = uploads.map(|list| {
        move || -> Result<Vec<Snapshot>> {
            Ok(list()?.into_iter().filter(|s| s.content.is_some() || s.error.is_some() || s.path.is_file()).collect())
        }
    });
    if let Some(uploads) = &uploads {
        let left = uploads()?;
        if !left.is_empty() {
            let before = dir.join("before");
            take(&before, &left)?;
            eprintln!("visualci: moved {} files left from before into {}", left.len(), before.display());
        }
    }
    let mut status = 0;
    let mut all = Vec::new();
    for i in 1..=runs {
        let folder = dir.join(format!("run-{i}"));
        std::fs::create_dir_all(&folder).with_context(|| format!("creating {}", folder.display()))?;
        let started = Instant::now();
        let code = run(&folder)?;
        eprintln!("visualci: run {i} of {runs} took {:.0} s (exit {code})", started.elapsed().as_secs_f64());
        // Ctrl-C (or another signal) ended it: stop here, nothing compared or sent
        if (129..160).contains(&code) {
            anyhow::bail!("run {i} of {runs} was stopped (exit {code}); each run so far is kept in {}", dir.display());
        }
        if status == 0 {
            status = code;
        }
        let mut snapshots = captured(&folder)?;
        if let Some(uploads) = &uploads {
            let files = uploads()?;
            if i < runs {
                take(&folder, &files)?;
                snapshots = captured(&folder)?;
            } else {
                // Left where the tests wrote them, to be sent; one sent through the CLI too counts once, as above
                for f in files {
                    snapshots.retain(|s| (&s.name, &s.platform) != (&f.name, &f.platform));
                    snapshots.push(f);
                }
            }
        }
        all.push(snapshots);
    }
    let unstable = unstable(&all)?;
    let last = all.pop().unwrap_or_default();
    Ok(Runs { status, last, unstable, dir })
}

/// Capture files into a folder, then remove them from where the tests wrote them.
fn take(dir: &Path, files: &[Snapshot]) -> Result<()> {
    capture(dir, files)?;
    for f in files.iter().filter(|f| f.content.is_none() && f.error.is_none()) {
        match std::fs::remove_file(&f.path) {
            // Listed twice (uploads entries that overlap)
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            other => other.with_context(|| format!("moving {}", f.path.display()))?,
        }
    }
    Ok(())
}

/// Say which snapshots are unstable, or that none are, and where each run's snapshots are.
pub fn report(runs: u32, done: &Runs) {
    if done.unstable.is_empty() && done.last.is_empty() {
        eprintln!("visualci: no run made a snapshot, so there was nothing to compare");
    } else if done.unstable.is_empty() {
        eprintln!("visualci: every snapshot came out the same in all {runs} runs");
    } else {
        let n = done.unstable.len();
        let what = if n == 1 { "snapshot differs" } else { "snapshots differ" };
        eprintln!("visualci: {n} {what} between runs (see https://visualci.com/docs/screenshots/deterministic/):");
        for (name, platform) in &done.unstable {
            let platform = if platform.is_empty() { String::new() } else { format!(" ({platform})") };
            eprintln!("  {name}{platform}");
        }
    }
    eprintln!("visualci: each run's snapshots are in {}", done.dir.display());
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
#[path = "stability_tests.rs"]
mod tests;
