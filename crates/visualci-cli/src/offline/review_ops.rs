//! Local VisualCI's review session and its writes, shared by `visualci review`'s server and `visualci mcp --local`
//! (sc-12046). Every path a write touches comes from visualci.yml's mappings (the snapshot's source and reference as
//! the comparison found them), never from a results folder or a request. Approving writes each new file over its
//! reference and stages it; "Also accept this version" writes it as the reference's next variant; rejecting a
//! reference a test tool updated in place restores it from git. Approving refuses a new file that changed since the
//! comparison read it. A results folder `visualci fetch` brought from CI is reviewed as it is, without comparing
//! again: the new files are its copies, checked against the hashes CI's comparison recorded.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use visualci_core::local::manifest::{Manifest, Page, Snapshot as Entry};
use visualci_core::local::{self, Compiled, State as Compared};

use super::review_api::{self as api, Reviews, Run};
use super::review_fetched::{self as fetched, Fetched};
use super::verify::{self, Layout, report};
pub use report::Staging;

/// What a session holds: the run, its reviews, and what an Undo needs.
pub struct Session {
    pub layout: Layout,
    pub manifest: Manifest,
    pub run: Run,
    pub reviews: Reviews,
    /// The link's token, which signs image addresses (review_guard.rs); empty where nothing is served.
    pub token: String,
    /// Each new file's SHA-256 when the comparison ran: approving refuses a file that has changed since, which isn't
    /// what the reviewer saw (the tests ran again while the page was open).
    shown: HashMap<PathBuf, String>,
    /// Variants this session added, by snapshot: the file, the pages as they were before, and the SHA-256 written.
    added: HashMap<String, (PathBuf, Vec<Page>, String)>,
    /// What approving wrote or deleted, by snapshot, for a later rejection to take back.
    approved: HashMap<String, Vec<PathBuf>>,
    /// The CI run whose results these are, when `visualci fetch` brought them: no file here is the tests' own, so
    /// every new file comes from the results folder and no reference was updated in place.
    pub fetched: Option<Fetched>,
}

/// Why a review action was refused, which each front end says in its own way (`visualci review`'s server answers
/// 409 or 404).
#[derive(Debug)]
pub enum Refused {
    /// The new file changed since the comparison read it: the relative path.
    Stale(String),
    /// The action doesn't apply to what's there.
    Conflict(&'static str),
    /// No such snapshot, page or variant in this run: what was asked for.
    Missing(&'static str),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale(file) => write!(
                f,
                "Changed since you looked: {file} is no longer the file this review compared (did the tests run again?)."
            ),
            Self::Conflict(message) => f.write_str(message),
            Self::Missing(what) => write!(f, "{what} isn't in this run"),
        }
    }
}

impl std::error::Error for Refused {}

/// What git prints in `base`, trimmed; None when it fails or prints nothing.
fn git(base: &Path, args: &[&str]) -> Option<String> {
    let out = verify::find::git(base, args).ok()?;
    Some(String::from_utf8_lossy(&out).trim().to_string()).filter(|s| !s.is_empty())
}

/// Starts a session: over the results `visualci fetch` brought from a CI run, when the results folder holds them and
/// `fresh` isn't asked for (compared here with this checkout's references, [`fetched::compare`]); else over a
/// comparison it runs now against `against` (for mappings with `against: git`). `start` says how to review a fetched
/// run.
///
/// # Errors
/// visualci.yml's and the comparison's errors, a fetched run [`fetched::compare`] refuses, or a new file that can't be
/// read.
pub fn session(against: &str, token: String, fresh: bool, start: fetched::Start) -> Result<Session> {
    let mut layout = verify::layout()?;
    if !fresh && let Some(mut f) = fetched::read(&layout)? {
        let manifest = fetched::compare(&mut layout, &mut f, start)?;
        let run = fetched::ci_run(run_of(&layout, &manifest), &f);
        return Ok(Session {
            layout,
            manifest,
            run,
            reviews: BTreeMap::new(),
            token,
            shown: HashMap::new(),
            added: HashMap::new(),
            approved: HashMap::new(),
            fetched: Some(f),
        });
    }
    let manifest = verify::verify(&layout, against, true)?;
    let run = run_of(&layout, &manifest);
    // The hashes of the bytes the comparison read, not of the files now: the tests may have written them again since
    let shown =
        manifest.snapshots.iter().filter_map(|e| Some((source(&layout, e)?, e.source_sha256.clone()?))).collect();
    Ok(Session {
        layout,
        manifest,
        run,
        reviews: BTreeMap::new(),
        token,
        shown,
        added: HashMap::new(),
        approved: HashMap::new(),
        fetched: None,
    })
}

/// This checkout's commit, if git says.
#[must_use]
pub fn head(l: &Layout) -> Option<String> {
    git(&l.base, &["rev-parse", "HEAD"])
}

/// The run as the screens show it: the repository's branch and commit, who ran it, and what it was compared with.
pub(crate) fn run_of(layout: &Layout, manifest: &Manifest) -> Run {
    Run {
        project: api::slug(&layout.base),
        branch: git(&layout.base, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_else(|| "local".into()),
        commit: git(&layout.base, &["rev-parse", "HEAD"]).unwrap_or_default(),
        created_at: git(&layout.base, &["log", "-1", "--format=%cI"]).unwrap_or_default(),
        user: git(&layout.base, &["config", "user.name"])
            .or_else(|| std::env::var("USER").ok())
            .unwrap_or_else(|| "you".into()),
        config: serde_json::to_value(&layout.config).ok(),
        references: references(layout, None),
        against: references(layout, manifest.against.as_deref()),
        dirty: git(&layout.base, &["status", "--porcelain", "--untracked-files=no"]).is_some(),
    }
}

/// Where the references are: each mapping's fixed folders, or visualci.yml's references when a mapping has none
/// (`{dir}/…`, `**/…`). With `against` (the revision an in-place run was compared with), an in-place mapping is that
/// revision, for the screens' "against …".
fn references(l: &Layout, against: Option<&str>) -> String {
    let mut roots: Vec<String> = l
        .mappings
        .iter()
        .map(|m| match m {
            Compiled::Files { reference, .. } => {
                let fixed: Vec<&str> = reference.split('/').take_while(|p| !p.contains(['{', '*'])).collect();
                fixed.join("/")
            }
            Compiled::Git { references } => against.map_or_else(|| references.root(), str::to_string),
        })
        .collect();
    roots.dedup();
    if roots.iter().any(String::is_empty) { "visualci.yml's references".into() } else { roots.join(", ") }
}

/// What approving has staged and isn't committed yet: the snapshots' references and the variants this session added.
#[must_use]
pub fn staged(s: &Session) -> Vec<String> {
    let mut paths: Vec<String> = s.manifest.snapshots.iter().map(|e| e.reference.clone()).collect();
    for (file, _, _) in s.added.values() {
        if let Ok(rel) = file.strip_prefix(&s.layout.base) {
            paths.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    let mut args: Vec<&str> = vec!["diff", "--cached", "--name-only", "--relative", "--"];
    args.extend(paths.iter().map(String::as_str));
    verify::find::git(&s.layout.base, &args)
        .map(|out| String::from_utf8_lossy(&out).lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// The file the tests wrote for a snapshot, which approving makes its reference.
fn source(l: &Layout, e: &Entry) -> Option<PathBuf> {
    e.source.as_ref().map(|s| l.base.join(s))
}

/// Whether a snapshot's reference was updated in place by its test tool, here: its mapping compares with git, and
/// the run is this checkout's (a fetched run's tool updated CI's checkout, not this one).
fn in_place(s: &Session, e: &Entry) -> bool {
    s.fetched.is_none() && matches!(s.layout.mappings.get(e.mapping), Some(Compiled::Git { .. }))
}

/// A snapshot's new file, as the comparison read it: the file the tests wrote here, or for a fetched run the copy in
/// its results folder that this machine compared; either checked against the hash of the bytes the comparison read.
fn new_bytes(s: &Session, e: &Entry) -> Result<Vec<u8>> {
    if s.fetched.is_none() {
        return report::read_checked(&s.layout.base, e).map_err(stale);
    }
    let (Some(f), Some(sha)) = (&s.fetched, &e.source_sha256) else { bail!("{}: no new file to approve", e.name) };
    let Some(copy) = f.copies.get(&e.name) else { bail!("{}: the run holds no new file for it", e.name) };
    fetched::read_copy(&f.results, copy, sha)
}

fn hash(file: &Path) -> Result<String> {
    Ok(visualci_core::sha256_hex(&std::fs::read(file).with_context(|| format!("reading {}", file.display()))?))
}

/// Refuses ([`Refused::Stale`]) when one of these snapshots' new files isn't the one the comparison read.
fn unchanged<'a>(s: &Session, entries: impl IntoIterator<Item = &'a Entry>) -> Result<()> {
    entries.into_iter().filter_map(|e| source(&s.layout, e)).try_for_each(|file| fresh(s, &file))
}

/// Refuses ([`Refused::Stale`]) when this new file isn't the one the comparison read. A fetched run's files aren't
/// here: [`new_bytes`] checks its copies.
fn fresh(s: &Session, file: &Path) -> Result<()> {
    if s.fetched.is_some() || s.shown.get(file).is_some_and(|before| hash(file).ok().as_ref() == Some(before)) {
        return Ok(());
    }
    Err(Refused::Stale(file.strip_prefix(&s.layout.base).unwrap_or(file).display().to_string()).into())
}

/// The index of the snapshot with this id ([`api::id`]).
#[must_use]
pub fn index_of(s: &Session, id: &str) -> Option<usize> {
    s.manifest.snapshots.iter().position(|e| api::id(&e.name) == id)
}

/// The names of the snapshots waiting for review, of those with these ids (all when None), `only` the `added` or
/// `changed` ones when given.
#[must_use]
pub fn waiting(s: &Session, ids: Option<&[String]>, only: Option<&str>) -> Vec<String> {
    let wanted = |e: &Entry| {
        !e.state.passes()
            // A run fetched from CI deletes references only when they're named, never with the rest
            && (e.state != Compared::Removed || s.fetched.is_none() || ids.is_some())
            && ids.is_none_or(|ids| ids.contains(&api::id(&e.name)))
            && match only {
                Some("added") => e.state == Compared::Added,
                Some("changed") => e.state != Compared::Added,
                _ => true,
            }
    };
    s.manifest.snapshots.iter().filter(|e| wanted(e)).map(|e| e.name.clone()).collect()
}

/// Stages these paths ([`report::stage_exact`]), for the front end to say when git failed or a file changed again.
fn stage(l: &Layout, items: &[report::Staged]) -> Staging {
    if items.is_empty() { Staging { ok: true, differs: Vec::new() } } else { report::stage_exact(&l.base, items) }
}

/// Approves (the new files become the references, staged) or rejects these snapshots, and records it. Rejecting a
/// snapshot this session approved takes back what approving wrote. Returns whether what changed is staged.
///
/// # Errors
/// [`Refused::Stale`] when approving a new file that changed since the comparison; a write or git's error.
pub fn review(s: &mut Session, names: Vec<String>, approve: bool) -> Result<Staging> {
    let _lock = report::lock(&s.layout)?;
    if approve {
        unchanged(s, s.manifest.snapshots.iter().filter(|e| names.contains(&e.name)))?;
    }
    let staged = decide(s, &names, approve)?;
    let verdict = if approve { "approved" } else { "rejected" };
    for name in names {
        s.reviews.insert(name, verdict);
    }
    Ok(staged)
}

/// Approving writes each new file over its reference and stages it. Rejecting a reference the tool updated in place
/// puts it back as git has it (a new one, which git doesn't have, is left for the person). Rejecting what this
/// session approved puts its references back as HEAD has them (or deletes one HEAD doesn't have). Other rejections
/// write nothing: the new file stays where the tests wrote it.
fn decide(s: &mut Session, names: &[String], approve: bool) -> Result<Staging> {
    let mut touched = Vec::new();
    for i in 0..s.manifest.snapshots.len() {
        let e = &s.manifest.snapshots[i];
        if !names.contains(&e.name) {
            continue;
        }
        let name = e.name.clone();
        if approve {
            let wrote = accept(s, e)?;
            s.approved.entry(name).or_default().extend(wrote.iter().map(|(path, _)| path.clone()));
            touched.extend(wrote);
        } else if in_place(s, e) {
            if e.state != Compared::Added {
                restore(s, &e.reference, None)?;
            } else if s.approved.contains_key(&name) {
                // A new file the tool wrote in place stays for the person; approving only staged it
                let reference = e.reference.clone();
                verify::find::git(&s.layout.base, &["rm", "--cached", "-q", "--ignore-unmatch", "--", &reference])
                    .with_context(|| format!("git couldn't unstage {reference}"))?;
            }
            s.approved.remove(&name);
        } else if let Some(wrote) = s.approved.get(&name).cloned() {
            for path in wrote {
                let rel = path.strip_prefix(&s.layout.base).unwrap_or(&path);
                let rel = rel.to_str().ok_or_else(|| anyhow::anyhow!("{} isn't UTF-8", rel.display()))?;
                take_back(s, &rel.replace('\\', "/"))?;
            }
            // Only once it's all back: a failure leaves the record, so rejecting again finishes the job
            s.approved.remove(&name);
        }
    }
    Ok(stage(&s.layout, &touched))
}

/// Approves one snapshot: its new file over its reference (a fetched run's from the results folder), or its reference
/// and variants deleted when it was removed. Returns the paths written or deleted, each with the bytes to stage.
fn accept(s: &Session, e: &Entry) -> Result<Vec<report::Staged>> {
    let base = &s.layout.base;
    if s.fetched.is_none() || e.source.is_none() {
        return report::accept(e, base, in_place(s, e)).map_err(stale);
    }
    let (reference, bytes) = (base.join(&e.reference), new_bytes(s, e)?);
    report::write(base, &reference, &bytes, false)?;
    Ok(vec![(reference, Some(bytes))])
}

/// A write's error, with a new file that changed since the comparison as [`Refused::Stale`].
fn stale(e: anyhow::Error) -> anyhow::Error {
    match e.downcast_ref::<report::Changed>() {
        Some(changed) => Refused::Stale(changed.0.clone()).into(),
        None => e,
    }
}

/// Puts a path approving wrote back as HEAD has it, in the working tree and the index; one HEAD doesn't have is
/// deleted and unstaged.
fn take_back(s: &Session, rel: &str) -> Result<()> {
    let base = &s.layout.base;
    // `HEAD:./path` is read from visualci.yml's folder, as `rel` is; `HEAD:path` would be from the repository's root
    if verify::find::git(base, &["cat-file", "-e", &format!("HEAD:./{rel}")]).is_ok() {
        return restore(s, rel, Some("HEAD"));
    }
    let path = base.join(rel);
    report::guard(base, &path)?;
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    verify::find::git(base, &["rm", "--cached", "-q", "--ignore-unmatch", "--", rel])
        .with_context(|| format!("git couldn't unstage {rel}"))?;
    Ok(())
}

/// Puts a reference back as `commit` has it (the commit the comparison read, by default), in the working tree and
/// the index.
fn restore(s: &Session, reference: &str, commit: Option<&str>) -> Result<()> {
    let commit = commit.or(s.manifest.against.as_deref()).unwrap_or("HEAD");
    report::guard(&s.layout.base, &s.layout.base.join(reference))?;
    // Literally: a reference named `a[b].png` puts back only that file
    verify::find::git(&s.layout.base, &["restore", "--source", commit, "--staged", "--worktree", "--", reference])
        .with_context(|| format!("git couldn't restore {reference}"))?;
    Ok(())
}

fn recompute(e: &mut Entry) {
    e.state = local::snapshot_state(&e.pages.iter().map(|p| p.state).collect::<Vec<_>>());
}

/// Writes a snapshot's new file (the bytes the comparison read) as its reference's next variant (`home.v2.png`,
/// `invoice.v2.pdf`), never over a file already there. With a mapping that updates references in place, the
/// reference goes back to git's, since the new file is now the variant; if that fails, the variant is deleted again.
/// Returns the variant's path and its bytes.
fn add_variant(s: &Session, e: &Entry) -> Result<(PathBuf, Vec<u8>)> {
    let l = &s.layout;
    let bytes = new_bytes(s, e)?;
    let reference = l.base.join(&e.reference);
    let next = local::next_variant(&local::variants(&reference))
        .ok_or_else(|| anyhow::anyhow!("{} has a variant numbered too high for another", e.reference))?;
    let to = local::variant_path(&reference, next);
    report::write(&l.base, &to, &bytes, true)?;
    if in_place(s, e)
        && let Err(err) = restore(s, &e.reference, None)
    {
        std::fs::remove_file(&to).ok();
        return Err(err);
    }
    Ok((to, bytes))
}

/// "Also accept this version" on the snapshot at `i`, from its page `position` (0-based): its new file becomes the
/// reference's next variant, staged in git, so every changed page of it now matches. Returns whether it's staged.
///
/// # Errors
/// [`Refused`] for a page that isn't there or isn't changed, or a new file that changed since the comparison; a
/// write or git's error.
pub fn variant(s: &mut Session, i: usize, position: u32) -> Result<Staging> {
    let e = &s.manifest.snapshots[i];
    let Some(page) = position.checked_add(1).and_then(|n| e.pages.iter().find(|p| p.page == n)) else {
        return Err(Refused::Missing("That page").into());
    };
    if page.state != Compared::Changed || e.source.is_none() {
        return Err(Refused::Conflict("Only a changed page can be accepted as a variant.").into());
    }
    if let Some(file) = source(&s.layout, e) {
        fresh(s, &file)?;
    }
    let _lock = report::lock(&s.layout)?;
    let (to, bytes) = add_variant(s, e)?;
    let sha = visualci_core::sha256_hex(&bytes);
    let staged = stage(&s.layout, &[(to.clone(), Some(bytes)), (s.layout.base.join(&e.reference), None)]);
    let n = to
        .file_stem()
        .and_then(|f| f.to_str())
        .and_then(|f| local::split_variant(f).1)
        .ok_or_else(|| anyhow::anyhow!("{} isn't a variant's name", to.display()))?;
    let e = &mut s.manifest.snapshots[i];
    let before = e.pages.clone();
    for p in e.pages.iter_mut().filter(|p| p.state == Compared::Changed) {
        p.state = Compared::Variant;
        p.variant = Some(n);
    }
    recompute(e);
    let name = e.name.clone();
    s.added.insert(name, (to, before, sha));
    Ok(staged)
}

/// Undoes [`variant`] on the snapshot at `i`: deletes the variant this session added (putting it back as the
/// reference, for a mapping that updates references in place) and the pages as they were. Refuses a variant whose
/// file changed since it was written. Returns whether it's staged.
///
/// # Errors
/// [`Refused`] when this session added no variant for it, or its file changed; a write or git's error.
pub fn undo_variant(s: &mut Session, i: usize) -> Result<Staging> {
    let name = s.manifest.snapshots[i].name.clone();
    let Some((file, before, sha)) = s.added.get(&name).cloned() else {
        return Err(Refused::Missing("A variant to undo").into());
    };
    let _lock = report::lock(&s.layout)?;
    let e = &s.manifest.snapshots[i];
    let l = &s.layout;
    report::guard(&l.base, &file)?;
    let bytes = std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
    if visualci_core::sha256_hex(&bytes) != sha {
        return Err(Refused::Conflict("The variant's file changed since it was written: undo it by hand.").into());
    }
    let reference = l.base.join(&e.reference);
    let mut items = vec![(file.clone(), None)];
    if in_place(s, e) {
        report::write(&l.base, &reference, &bytes, false)?;
        items.push((reference, Some(bytes)));
    }
    std::fs::remove_file(&file)?;
    let staged = stage(l, &items);
    s.added.remove(&name);
    let e = &mut s.manifest.snapshots[i];
    e.pages = before;
    recompute(e);
    Ok(staged)
}
