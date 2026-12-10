//! `visualci verify`: Local VisualCI's check (sc-12046). Compares the screenshots and PDFs a test run wrote with the
//! references the repository keeps, where visualci.yml's `local.snapshots` says, with no hosted service. It exits 0
//! when everything matches a reference or one of its variants, 1 when something changed, is new or was removed, 2 on
//! an error. It writes the manifest and what changed to the results folder (for `visualci review` and `report`, and as
//! CI's artifact), and with `--update` makes the new files the references and stages them in git.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use visualci_core::config::Config;
use visualci_core::local::manifest::{self, MANIFEST, Manifest, VERSION};
use visualci_core::local::{self, Compiled, Rules};

use crate::config_file;

#[path = "verify_compare.rs"]
pub(crate) mod compare;
#[path = "verify_find.rs"]
pub(crate) mod find;
#[path = "verify_report.rs"]
pub(crate) mod report;

/// `visualci verify`'s arguments.
#[derive(clap::Args)]
pub struct VerifyArgs {
    /// The commit that mappings with `against: git` compare with. Default HEAD.
    #[arg(long, default_value = "HEAD")]
    pub against: String,
    /// Make every changed and new file its reference, delete the references of removed snapshots, and stage them in
    /// git. Variants are left as they are.
    #[arg(long)]
    pub update: bool,
    /// Print the manifest as JSON instead of the summary.
    #[arg(long)]
    pub json: bool,
    /// Also write `visualci report`'s page (html, or `--report zip`) into the results folder, with every page's
    /// images. It never changes the exit status: a report that can't be written is a warning.
    #[arg(long, value_enum, num_args = 0..=1, default_missing_value = "html")]
    pub report: Option<crate::offline::report::Format>,
}

/// Where things are: visualci.yml's folder, the results folder, and the mappings.
pub struct Layout {
    pub base: PathBuf,
    pub results: PathBuf,
    pub config: Config,
    pub mappings: Vec<Compiled>,
}

/// Reads visualci.yml and its `local:`.
///
/// # Errors
/// No visualci.yml, no `local.snapshots`, or one that doesn't compile.
pub fn layout() -> Result<Layout> {
    let Some(found) = config_file::discover()? else {
        bail!("there's no visualci.yml here or in a folder above: run `visualci init` to write one");
    };
    let base = found.dir().to_path_buf();
    let config = found.config;
    let local = config.local.clone().unwrap_or_default();
    if local.snapshots.is_empty() {
        bail!(
            "visualci.yml has no `local.snapshots`, which say where your tests write screenshots and PDFs and where \
             their references are: run `visualci init` to propose them"
        );
    }
    let mappings = local.snapshots.iter().map(|m| m.compile().map_err(anyhow::Error::msg)).collect::<Result<_>>()?;
    let results = local.results_dir(&base);
    local::refuse_links(&base, &results).map_err(anyhow::Error::msg)?;
    Ok(Layout { base, results, config, mappings })
}

/// Empties the results folder, refusing one that has files but no manifest: it isn't ours to delete. Entries are
/// removed as they are: a symbolic link is removed, never followed.
fn clear_results(results: &Path) -> Result<()> {
    if std::fs::symlink_metadata(results).is_ok_and(|m| m.is_dir()) {
        let entries: Vec<PathBuf> = std::fs::read_dir(results)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
        let theirs = entries.iter().any(|p| p.file_name().is_some_and(|n| !manifest::is_bookkeeping(n)));
        if theirs && !std::fs::symlink_metadata(results.join(MANIFEST)).is_ok_and(|m| m.is_file()) {
            bail!(
                "{} has files but no {MANIFEST}: it isn't a results folder from `visualci verify`, so it was left \
                 alone. Set `local: {{results: <folder>}}` in visualci.yml to another folder",
                results.display()
            );
        }
        for path in entries {
            let real_dir = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
            let gone = if real_dir { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            gone.with_context(|| format!("clearing {}", path.display()))?;
        }
    }
    std::fs::create_dir_all(results).with_context(|| format!("creating {}", results.display()))?;
    std::fs::write(results.join(".gitignore"), "*\n")?;
    Ok(())
}

/// Removes cached PDF pages no run has used for 30 days. Only plain folders directly in the cache are touched.
fn prune_cache(used: &BTreeSet<String>) {
    const MONTH: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);
    let Some(root) = compare::cache_root() else { return };
    for entry in std::fs::read_dir(&root).into_iter().flatten().filter_map(std::result::Result::ok) {
        let path = entry.path();
        let is_dir = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
        let age =
            std::fs::symlink_metadata(path.join("done")).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        let stale = age.is_none_or(|a| a > MONTH);
        if is_dir && stale && !used.contains(&*entry.file_name().to_string_lossy()) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// What draws PDF pages here: `mutool 1.26.3 140dpi`.
pub(crate) fn renderer(engine: &str, dpi: u32) -> String {
    let version = (engine == "mutool")
        .then(|| Command::new("mutool").arg("-v").output().ok())
        .flatten()
        .map(|o| String::from_utf8_lossy(&o.stderr).to_string() + &String::from_utf8_lossy(&o.stdout))
        .and_then(|s| {
            s.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).map(String::from)
        });
    match version {
        Some(v) => format!("{engine} {v} {dpi}dpi"),
        None => format!("{engine} {dpi}dpi"),
    }
}

/// What draws PDF pages, and at what resolution, from visualci.yml's `pdf:`.
pub(crate) fn pdf_settings(l: &Layout) -> (&str, u32) {
    let dpi = l.config.pdf.as_ref().and_then(|p| p.dpi).and_then(|d| u32::try_from(d).ok()).unwrap_or(140);
    let engine = l.config.pdf.as_ref().and_then(|p| p.engine.as_ref()).map_or("mutool", |e| e.as_str());
    (engine, dpi)
}

/// What a comparison into `results` needs, from visualci.yml.
pub(crate) fn compare_ctx<'a>(l: &'a Layout, results: &'a Path, keep_all: bool) -> compare::Ctx<'a> {
    let (engine, dpi) = pdf_settings(l);
    compare::Ctx {
        base: &l.base,
        results,
        rules: Rules { config: Some(&l.config) },
        engine,
        dpi,
        cached: BTreeSet::new(),
        renderer: None,
        keep_all,
        untrusted: false,
    }
}

/// Runs the comparison and writes the results folder; `keep_all` copies every page, not only those that need approval.
///
/// # Errors
/// A folder that can't be read or written, an image that doesn't decode, or a PDF that can't be drawn.
pub fn verify(l: &Layout, against: &str, keep_all: bool) -> Result<Manifest> {
    let (found, commit) = crate::client::timed_with(
        || find::all(&l.base, &l.mappings, against, &[l.results.as_path()]),
        |r| match r {
            Ok((found, _)) => format!("found {} files to compare", found.len()),
            Err(_) => "looked for the files to compare".into(),
        },
    )?;
    clear_results(&l.results)?;
    let mut ctx = compare_ctx(l, &l.results, keep_all);
    let mut snapshots = Vec::with_capacity(found.len());
    for (i, f) in found.iter().enumerate() {
        snapshots.push(crate::client::timed(
            || format!("compared {}", f.reference),
            || compare::snapshot(&mut ctx, f, i + 1),
        )?);
    }
    prune_cache(&ctx.cached);
    let manifest = Manifest {
        version: VERSION,
        passed: snapshots.iter().all(|s| s.state.passes()),
        renderer: ctx.renderer.take(),
        against: commit,
        snapshots,
    };
    // What review and report check a fetched manifest against, so a gap between the two shows here first
    manifest.check(&l.mappings).map_err(anyhow::Error::msg).context("the manifest verify wrote")?;
    crate::client::timed(
        || format!("wrote {}", l.results.join(MANIFEST).display()),
        || std::fs::write(l.results.join(MANIFEST), serde_json::to_vec_pretty(&manifest)?).map_err(anyhow::Error::from),
    )?;
    Ok(manifest)
}

/// `visualci verify`: returns the exit status (0 passed, 1 needs approval).
///
/// # Errors
/// As [`verify`], and for `--update`, a file that can't be written.
pub fn run(args: &VerifyArgs) -> Result<i32> {
    let l = layout()?;
    // A report shows every page, unchanged ones too, as review does
    let manifest = verify(&l, &args.against, args.report.is_some())?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&manifest)?);
    } else {
        report::summary(&manifest, &l, args.update);
    }
    if let Some(format) = args.report {
        match crate::offline::report::write(format, None, Default::default()) {
            Ok(path) => eprintln!("visualci: wrote the report, {}", path.display()),
            Err(e) => eprintln!("visualci: warning: couldn't write the report: {e:#}"),
        }
    }
    if args.update && !manifest.passed {
        report::update(&manifest, &l)?;
        return Ok(0);
    }
    Ok(i32::from(!manifest.passed))
}
