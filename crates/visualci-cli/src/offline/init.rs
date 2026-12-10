//! `visualci init`: Local VisualCI's setup (sc-12046). Looks at the repository for where its tests write screenshots
//! and PDFs and where their references are, and writes visualci.yml's `local.snapshots`. It never changes the tests,
//! their setup or the CI workflows.
//!
//! Test tools that keep references come first ([`tools`]), then folders of new files that mirror committed ones, then
//! folders of new files with no references yet ([`folders`]). A file one proposal covers isn't proposed again.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use visualci_core::local::{LocalConfig, Mapping};

use crate::config_file;

#[path = "init_folders.rs"]
mod folders;
#[path = "init_scan.rs"]
mod scan;
#[path = "init_tools.rs"]
mod tools;

/// `visualci init`'s arguments.
#[derive(clap::Args)]
pub struct InitArgs {
    /// Print the mappings instead of writing visualci.yml.
    #[arg(long)]
    pub print: bool,
}

/// One mapping `init` proposes, and what it found for it.
pub struct Proposal {
    /// What it found: the tool, or the folder.
    pub tool: String,
    pub mapping: Mapping,
    /// The command that runs the tests so they write the files the mapping reads.
    pub run: Option<String>,
    pub note: Option<String>,
    /// Patterns for the tool's own output (copies, diffs), which no other proposal should map.
    pub output: Vec<String>,
    /// Committed files it covers, and files a test run wrote.
    pub references: usize,
    pub new: usize,
}

impl Proposal {
    fn new(tool: &str, mapping: Mapping) -> Self {
        Self { tool: tool.to_string(), mapping, run: None, note: None, output: Vec::new(), references: 0, new: 0 }
    }

    fn run(mut self, command: &str) -> Self {
        self.run = Some(command.to_string());
        self
    }

    fn note(mut self, note: String) -> Self {
        self.note = Some(note);
        self
    }
}

/// Every proposal for the repository at `base`, in the order they go into visualci.yml.
///
/// # Errors
/// Not a git repository, or a folder that can't be read.
pub fn propose(base: &Path) -> Result<Vec<Proposal>> {
    let mut repo = scan::Repo::scan(base)?;
    let mut out: Vec<Proposal> = Vec::new();
    let mut accept = |repo: &mut scan::Repo, found: Vec<Proposal>| {
        for mut p in found {
            if p.mapping.compile().is_ok() && !out.iter().any(|o| o.mapping == p.mapping) {
                (p.references, p.new) = repo.claim(&p.mapping, &p.output);
                out.push(p);
            }
        }
    };
    let found = tools::detect(&repo);
    accept(&mut repo, found);
    let found = folders::mirrors(&repo);
    accept(&mut repo, found);
    let found = folders::without_references(&repo);
    accept(&mut repo, found);
    Ok(out)
}

/// The proposals as visualci.yml's `local:`, each under a comment naming what it found.
#[must_use]
pub fn yaml(proposals: &[Proposal]) -> String {
    let plain = |v: &str| v.chars().all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c));
    let quote = |v: &str| if plain(v) { v.to_string() } else { serde_json::to_string(v).unwrap_or_default() };
    let mut out = String::from("local:\n  snapshots:\n");
    for p in proposals {
        let comment = p.run.as_ref().map_or(p.tool.clone(), |run| format!("{}: {run}", p.tool));
        out.push_str(&format!("    # {comment}\n"));
        let m = &p.mapping;
        let fields =
            [("new", &m.new), ("reference", &m.reference), ("references", &m.references), ("against", &m.against)];
        for (i, (key, value)) in fields.iter().filter_map(|(k, v)| Some((k, v.as_deref()?))).enumerate() {
            out.push_str(&format!("    {} {key}: {}\n", if i == 0 { "-" } else { " " }, quote(value)));
        }
        if m.complete {
            out.push_str("      complete: true\n");
        }
    }
    out
}

/// What it found, one proposal to a few lines.
fn summary(proposals: &[Proposal]) -> String {
    let mut out = String::new();
    for p in proposals {
        let counts: Vec<String> = [(p.references, "reference"), (p.new, "new file")]
            .into_iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}{}", if n == 1 { "" } else { "s" }))
            .collect();
        let counts = if counts.is_empty() { "none yet".to_string() } else { counts.join(", ") };
        out.push_str(&format!("  {}: {counts}\n", p.tool));
        if let Some(run) = &p.run {
            out.push_str(&format!("    Run the tests with: {run}\n"));
        }
        if let Some(note) = &p.note {
            out.push_str(&format!("    {note}\n"));
        }
    }
    out
}

/// The folder visualci.yml is in, or goes in (the repository's top), and the file if there is one.
fn target(cwd: &Path) -> Result<(PathBuf, Option<PathBuf>)> {
    if let Some(found) = config_file::find(cwd) {
        let dir = found.parent().map_or_else(|| cwd.to_path_buf(), Path::to_path_buf);
        return Ok((dir, Some(found)));
    }
    let top = crate::offline::verify::find::git(cwd, &["rev-parse", "--show-toplevel"]).map_err(|_| {
        anyhow::anyhow!("{} isn't in a git repository: Local VisualCI keeps references in git", cwd.display())
    })?;
    Ok((PathBuf::from(String::from_utf8_lossy(&top).trim()), None))
}

/// Runs `visualci init`.
///
/// # Errors
/// Nothing found, a visualci.yml that already has `local:`, or one that can't be read or written.
pub fn run(args: &InitArgs) -> Result<()> {
    let cwd = std::env::current_dir().context("reading the current folder")?;
    let (base, existing) = target(&cwd)?;
    let proposals =
        crate::client::timed(|| "looked through the repository's images and PDFs".into(), || propose(&base))?;
    if proposals.is_empty() {
        bail!(
            "found no screenshots or PDFs from tests, and no test tool that keeps references: run your tests so they \
             write their files, then run `visualci init` again"
        );
    }
    let block = yaml(&proposals);
    let path = existing.clone().unwrap_or_else(|| base.join("visualci.yml"));
    let shown = path.strip_prefix(&cwd).unwrap_or(&path).display().to_string();
    let before = existing.as_ref().map(std::fs::read_to_string).transpose().context("reading visualci.yml")?;
    print!("Found:\n{}", summary(&proposals));
    let has_local = before.as_deref().and_then(|t| config_file::parse(t).ok()).is_some_and(|c| c.local.is_some());
    if args.print || has_local {
        print!("\n{block}");
        if has_local {
            bail!("{shown} already has `local:`: replace it with the block above to use these mappings");
        }
        return Ok(());
    }
    let text = match &before {
        Some(text) if text.trim().is_empty() => block,
        Some(text) => format!("{}\n\n{block}", text.trim_end()),
        None => format!("# Local VisualCI: where your tests write screenshots and PDFs, and their references\n{block}"),
    };
    // What's written must read back and pass verify's checks.
    let config = config_file::parse(&text).context("the proposed visualci.yml")?;
    let local: LocalConfig = config.local.unwrap_or_default();
    local.validate().map_err(anyhow::Error::msg)?;
    std::fs::write(&path, text).with_context(|| format!("writing {shown}"))?;
    println!("\nWrote local.snapshots to {shown}. Next: run your tests, then `visualci verify`.");
    Ok(())
}
