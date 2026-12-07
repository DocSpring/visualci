//! `visualci`: VisualCI's command-line client.

mod ancestors;
mod ci;
mod client;
mod config_file;
mod credentials;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use serde_json::json;
use visualci_core::adapters::Framework;
use visualci_core::diff::{DiffOptions, diff};
use visualci_core::pdf::{self, Method};
use visualci_core::snapshot_text::Format;

use crate::client::{Client, Snapshot};

#[derive(Parser)]
#[command(name = "visualci", version, about = "Visual regression testing for documents, browsers and apps")]
struct Cli {
    /// Print how long hashing, each API call and the uploads take.
    #[arg(long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Clone)]
struct Connection {
    /// The server (default $VISUALCI_API_URL, else https://api.visualci.com).
    #[arg(long, global = true)]
    api_url: Option<String>,
    /// A project token (default $VISUALCI_TOKEN, else the token `visualci login` stored).
    #[arg(long, global = true)]
    token: Option<String>,
    /// `org/project`, for a personal token (default $VISUALCI_PROJECT, else visualci.yml's `project`).
    #[arg(long, global = true)]
    project: Option<String>,
}

#[derive(Args, Clone)]
struct BuildOptions {
    /// `ci` or `local`. Default: `ci` when the CLI detects a CI provider (or `CI=true`), else `local`. Local builds
    /// get no GitHub check; approving one sets the baselines for its branch and environment.
    #[arg(long)]
    mode: Option<String>,
    /// Several suites in one project each get their own build name.
    #[arg(long, default_value = "default")]
    name: String,
    /// Number of parallel shards that will finalize this build.
    #[arg(long, default_value_t = 1)]
    shards: i32,
    /// The build has only some of the project's snapshots: missing ones aren't "removed".
    #[arg(long)]
    subset: bool,
    /// Shards that each run `build create` with the same nonce (e.g. `$CIRCLE_WORKFLOW_ID-rspec`) share one build.
    #[arg(long)]
    nonce: Option<String>,
    /// Where the screenshots were taken, overriding the detected `ci`, `local-mac` or `local-linux` (and
    /// $VISUALCI_ENVIRONMENT). Screenshots keep a baseline set per environment.
    #[arg(long)]
    environment: Option<String>,
}

#[derive(Args, Clone)]
struct SnapshotOptions {
    /// Added before every snapshot name.
    #[arg(long, default_value = "")]
    prefix: String,
    /// Keep each file's extension in its snapshot name (`welcome.html`), so files that differ only by their
    /// extension are different snapshots.
    #[arg(long)]
    keep_extension: bool,
    /// Platform tag, part of the baseline key (e.g. `ios-26.1/iphone-16`).
    #[arg(long, default_value = "")]
    platform: String,
    /// Diff threshold for these snapshots: 0 exact, else a perceptual colour threshold (0..1).
    #[arg(long)]
    threshold: Option<f64>,
    /// Render engine for PDFs: `pdfbox` or `mutool` (default: the project's).
    #[arg(long)]
    engine: Option<String>,
    /// How text files are compared: `text`, `json` (keys sorted) or `html` (attributes sorted, whitespace
    /// collapsed). Default: from each file's extension (`.json`, `.html`), else plain text.
    #[arg(long)]
    format: Option<String>,
    /// Read test frameworks' snapshot files and send one snapshot per test: `jest`, `vitest`, `insta`, `syrupy`,
    /// `rspec` (rspec-snapshot), or `auto` to detect each file's. Directories are searched for `.snap` and `.ambr`
    /// files; names are the file's path without `__snapshots__/` and the extension, then the test's name.
    #[arg(long, value_name = "FRAMEWORK")]
    from: Option<String>,
}

#[derive(Subcommand)]
enum Command {
    /// Print the fingerprint of each PDF or image as JSON.
    Fingerprint { files: Vec<PathBuf> },
    /// Compare two images locally and print the result as JSON.
    Diff {
        base: PathBuf,
        head: PathBuf,
        /// 0 for exact; otherwise a perceptual colour threshold (0..1).
        #[arg(long, default_value_t = 0.0)]
        threshold: f64,
        /// Don't count anti-aliased pixels (perceptual mode).
        #[arg(long)]
        ignore_anti_aliasing: bool,
        /// Write an overlay image (changes in red) here.
        #[arg(long)]
        overlay: Option<PathBuf>,
    },
    /// Check that PDF fingerprints are stable: compare same-named PDFs in two directories (two runs of the same
    /// tests). Exits 1 when any fingerprint differs.
    CompareRuns { first: PathBuf, second: PathBuf },
    /// Sign in from this machine: prints a code to approve in the browser, then keeps a personal access token (in
    /// the macOS Keychain, else a file only you can read). Commands use it when VISUALCI_TOKEN isn't set.
    Login {
        /// Don't open the browser; print the link only.
        #[arg(long)]
        no_browser: bool,
        #[command(flatten)]
        connection: Connection,
    },
    /// Forget the token `visualci login` kept for this server.
    Logout {
        #[command(flatten)]
        connection: Connection,
    },
    /// Builds on the server.
    #[command(subcommand)]
    Build(BuildCommand),
    /// The repository's visualci.yml.
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Add files (PDFs, images, text, JSON, HTML) or directories of them to a build. Snapshot names come from file
    /// paths. With `--from`, test frameworks' snapshot files (Jest, Vitest, insta, syrupy, rspec-snapshot) are split
    /// into one snapshot per test. With no paths and no manifest, sends the `uploads` listed in visualci.yml.
    Upload {
        paths: Vec<PathBuf>,
        /// A file listing snapshots, as a JSON array or JSON Lines: `{"name", "path", "platform"?, "threshold"?,
        /// "engine"?, "format"?, "ignore"?}`. Used by client libraries and test helpers, which choose names
        /// themselves. `ignore` (`{"json_paths": [...], "text_patterns": [...]}`) applies to that snapshot only. A test
        /// that crashed before writing its file sends `{"name", "error", "kind"?}` with no `path`: the snapshot shows
        /// as failed under its own name.
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// The build (default $VISUALCI_BUILD_ID).
        #[arg(long)]
        build: Option<String>,
        /// Succeed when the paths hold nothing to upload. Without it, finding nothing is an error.
        #[arg(long)]
        allow_empty: bool,
        #[command(flatten)]
        snapshot: SnapshotOptions,
        #[command(flatten)]
        connection: Connection,
    },
    /// Report that a test crashed before it wrote a snapshot's file: the build shows the snapshot as failed under its
    /// own name, with this message beside the last approved version, instead of "removed". The build fails, as it does
    /// for a file that never arrived.
    ///
    ///   visualci fail invoices/acme --message "AttributeError: 'NoneType' object has no attribute 'total'"
    Fail {
        /// The snapshot's name, as the test would have sent it.
        name: String,
        /// What went wrong: the error and, ideally, where.
        #[arg(long, required_unless_present = "message_file", conflicts_with = "message_file")]
        message: Option<String>,
        /// Read the message from this file (a stack trace, the test's output).
        #[arg(long)]
        message_file: Option<PathBuf>,
        /// `document`, `image` or `text`. Default: from the name's extension, else a document.
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, default_value = "")]
        platform: String,
        #[arg(long)]
        build: Option<String>,
        #[command(flatten)]
        connection: Connection,
    },
    /// Add one file to a build under the given name.
    Snapshot {
        name: String,
        file: PathBuf,
        #[arg(long)]
        build: Option<String>,
        #[command(flatten)]
        snapshot: SnapshotOptions,
        #[command(flatten)]
        connection: Connection,
    },
    /// Compare some snapshots of a build now, before it's finalized: a local run checks each test's snapshots as the
    /// test makes them. Prints each changed or new snapshot with its link and exits 1 when there's any; with --wait,
    /// asks again while PDFs render (exit 3 when it times out).
    Compare {
        /// Snapshot names, as uploaded.
        names: Vec<String>,
        #[arg(long, default_value = "")]
        platform: String,
        #[arg(long)]
        build: Option<String>,
        #[arg(long)]
        wait: bool,
        /// Seconds to wait.
        #[arg(long, default_value_t = 120)]
        timeout: u64,
        /// Print every snapshot's result as JSON Lines instead.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        connection: Connection,
    },
    /// Run a test command inside one build: create the build, run the command with VISUALCI_BUILD_ID and
    /// VISUALCI_MODE (`local` or `ci`) set (so every
    /// test, process or worker that sends snapshots adds them to this build), then finalize it when the command ends,
    /// even when the tests fail or are interrupted (Ctrl-C), wait for the result and print what changed. A local run
    /// is a subset: what it didn't send isn't "removed". Exits with the command's status when it failed, else 0 when
    /// CI should pass, 1 when it shouldn't, 3 when the result didn't come in time and 4 when out of credits.
    ///
    ///   visualci test -- cargo test
    ///   visualci test --upload -- npx jest -u
    Test {
        /// The test command and its arguments, after `--`.
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true, value_name = "COMMAND")]
        command: Vec<String>,
        /// After the command, also send visualci.yml's `uploads` (for test runners that write snapshot files).
        #[arg(long)]
        upload: bool,
        /// Finalize and exit with the command's status, without waiting for the result.
        #[arg(long)]
        no_wait: bool,
        /// Seconds to wait for the result.
        #[arg(long, default_value_t = 900)]
        timeout: u64,
        #[command(flatten)]
        options: BuildOptions,
        #[command(flatten)]
        snapshot: SnapshotOptions,
        #[command(flatten)]
        connection: Connection,
    },
    /// Record a gallery version: keep what the project's gallery published at this commit, for good, at its own URLs
    /// (`/g/<org>/<project>@<key>.json`), listed in every manifest. Run it where a release is made, after the commit's
    /// default-branch build is approved: in a release or tag workflow, or by hand. Without a version, it uses the tag
    /// the CI provider builds, else the commit's own tag. Exits 0 when recorded (or recorded before at this commit),
    /// 1 when refused (the version is taken by another commit, or the gallery published nothing here).
    ///
    ///   visualci release v2.0.0
    ///   visualci release          # in a tag workflow
    Release {
        /// The version, as you name it: `v2.0.0`. Default: the CI provider's tag, else `git describe --exact-match --tags`.
        version: Option<String>,
        #[command(flatten)]
        connection: Connection,
    },
    /// Publish a full set of screenshots from any machine, for a project's gallery: a CI-mode build of everything in the
    /// paths (what it doesn't send is removed), on the current branch and commit (outside git: the project's default
    /// branch, and a commit made from the files), in the gallery's environment (visualci.yml's `gallery.environment`,
    /// else `ci`). It lands in the builds list like any build: once it's approved
    /// on the default branch, the gallery serves it. Exits 0 when the build completed (changed or not), 1 when it
    /// failed, 3 when the result didn't come in time and 4 when out of credits.
    ///
    ///   visualci publish screenshots
    ///   visualci publish --environment laptop screenshots
    Publish {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// The environment to publish in. Default: visualci.yml's `gallery.environment`, else `ci`.
        #[arg(long)]
        environment: Option<String>,
        #[command(flatten)]
        snapshot: SnapshotOptions,
        /// The suite's name: its own (`gallery`) by default, so a push from a laptop never mixes with the CI builds'
        /// suites, whose baselines each come from that suite's newest CI build.
        #[arg(long, default_value = "gallery")]
        name: String,
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        #[command(flatten)]
        connection: Connection,
    },
    /// One-shot local check: create a local build, upload, wait, and print what changed. Renders happen on the
    /// server, so a laptop gets the same pixels as CI.
    Check {
        paths: Vec<PathBuf>,
        #[command(flatten)]
        snapshot: SnapshotOptions,
        #[arg(long, default_value = "default")]
        name: String,
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        #[command(flatten)]
        connection: Connection,
    },
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Check visualci.yml (the nearest one from here up, or the file given) and print what it sets. Exits 1 when it's
    /// invalid.
    Check { file: Option<PathBuf> },
    /// Print the JSON Schema for visualci.yml.
    Schema,
}

#[derive(Subcommand)]
enum BuildCommand {
    /// Create a build and print its id (export it as VISUALCI_BUILD_ID).
    Create {
        #[command(flatten)]
        options: BuildOptions,
        #[command(flatten)]
        connection: Connection,
    },
    /// Finalize a shard (or the whole build). With --wait, wait for the result and exit 0 when CI should pass.
    Finalize {
        #[arg(long)]
        build: Option<String>,
        #[arg(long)]
        shard: Option<i32>,
        #[arg(long)]
        wait: bool,
        /// Seconds to wait.
        #[arg(long, default_value_t = 900)]
        timeout: u64,
        /// The build may have no snapshots on purpose (a CI run that skipped the tests). Without it, a build that was
        /// sent none fails.
        #[arg(long)]
        allow_empty: bool,
        /// Why the build has no snapshots, like "inputs unchanged": implies --allow-empty, and the build's summary
        /// (its check and its page) shows it with the build its baseline came from.
        #[arg(long)]
        empty_reason: Option<String>,
        #[command(flatten)]
        connection: Connection,
    },
    /// A project's newest builds, or with --waiting only those whose changes wait for a review (the MCP server's
    /// `list_builds`).
    List {
        /// Only builds whose changes wait for a review.
        #[arg(long)]
        waiting: bool,
        /// Only this branch's builds.
        #[arg(long)]
        branch: Option<String>,
        /// How many, newest first (default 20, at most 100).
        #[arg(long)]
        limit: Option<u64>,
        /// Print the tool's whole result as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        connection: Connection,
    },
    /// What a build changed, the largest change first (the MCP server's `get_build`).
    Show {
        /// The build's number (as in its URL) or id.
        build: String,
        /// Also list unchanged snapshots.
        #[arg(long)]
        all: bool,
        /// Skip this many listed snapshots (for the next page).
        #[arg(long)]
        offset: Option<u32>,
        /// List at most this many snapshots (default 30, at most 200).
        #[arg(long)]
        limit: Option<u32>,
        /// Print the tool's whole result as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        connection: Connection,
    },
    /// One snapshot's comparison, page by page: changed regions, text diffs and images (the MCP server's
    /// `get_snapshot`). Images are saved with --save-images.
    Snapshot {
        /// The build's number or id.
        build: String,
        /// The snapshot's name, as `build show` lists it.
        name: String,
        /// The snapshot's platform, when the name is on more than one.
        #[arg(long, default_value = "")]
        platform: String,
        /// Pages to include images for (default: the first three changed pages).
        #[arg(long, value_delimiter = ',')]
        pages: Vec<i32>,
        /// Which images: `all` (base, head and diff; the default), `diff`, `head`, `base` or `none`.
        #[arg(long)]
        images: Option<String>,
        /// `changed` crops each image to the changed regions.
        #[arg(long)]
        crop: Option<String>,
        /// Scale images down to this width in pixels (default 1200).
        #[arg(long)]
        max_width: Option<u32>,
        /// Compare with `baseline` (the default), `previous` (the branch's previous build) or a build number.
        #[arg(long)]
        against: Option<String>,
        /// Save the images in this directory (created if needed), named by page and side.
        #[arg(long, value_name = "DIR")]
        save_images: Option<PathBuf>,
        /// Print the tool's whole result as JSON (images as base64).
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        connection: Connection,
    },
    /// Download a build's images as one archive and unpack it: `<name>/{base,head,diff}.png` (per page for documents)
    /// and a manifest.json listing each snapshot's state, changed fraction and regions. For a build with many changes,
    /// to look closely or run your own checks over the folder.
    Download {
        /// The build's number or id.
        build: String,
        /// Which snapshots.
        #[arg(long, default_value = "changed", value_parser = ["changed", "added", "removed", "unchanged", "all"])]
        state: String,
        /// Which images of each page: base, head, diff and regions (the head cropped to its changes). Default: base,
        /// head and diff.
        #[arg(long, value_delimiter = ',', value_parser = ["base", "head", "diff", "regions"])]
        sides: Vec<String>,
        /// Only snapshots whose name matches this glob, like 'v2/pdfjs/**'.
        #[arg(long)]
        glob: Option<String>,
        /// The directory to unpack into (created if needed). Default: visualci-build-<build>.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// Seconds to wait for the server to build the archive.
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        /// Print the download as JSON (with the files written) instead of a summary.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        connection: Connection,
    },
    /// Approve or reject a build's changes (the MCP server's `review`). Approved snapshots become the baseline.
    Review {
        /// The build's number or id.
        build: String,
        #[arg(value_parser = ["approve", "reject"])]
        action: String,
        /// Only these snapshots (repeat the option); default: all the build's changes.
        #[arg(long = "snapshot", value_name = "NAME")]
        snapshots: Vec<String>,
        /// Only the build's new snapshots (`added`) or only its changed ones (`changed`).
        #[arg(long, value_parser = ["added", "changed"])]
        only: Option<String>,
        /// With reject: why, left as a comment on each rejected snapshot (Markdown).
        #[arg(long)]
        comment: Option<String>,
        /// Print the tool's whole result as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        connection: Connection,
    },
    /// Print a build's status as JSON.
    Status {
        #[arg(long)]
        build: Option<String>,
        #[command(flatten)]
        connection: Connection,
    },
}

/// An object without its null fields: the MCP tools take a missing argument as its default.
fn without_nulls(mut value: serde_json::Value) -> serde_json::Value {
    if let Some(map) = value.as_object_mut() {
        map.retain(|_, v| !v.is_null());
    }
    value
}

/// What `build download` unpacked: "12 snapshots (10 changed, 2 added), 37 files, 4.2 MB into visualci-build-7/".
fn download_summary(download: &serde_json::Value, dir: &Path, files: usize) -> String {
    let summary = &download["summary"];
    let snapshots = summary["snapshots"].as_u64().unwrap_or(0);
    let by_state: Vec<String> = summary["by_state"]
        .as_object()
        .map(|m| m.iter().map(|(state, n)| format!("{n} {state}")).collect())
        .unwrap_or_default();
    let states = if by_state.is_empty() { String::new() } else { format!(" ({})", by_state.join(", ")) };
    #[allow(clippy::cast_precision_loss)]
    let mb = download["bytes"].as_u64().unwrap_or(0) as f64 / 1_000_000.0;
    let plural = if snapshots == 1 { "" } else { "s" };
    format!(
        "{snapshots} snapshot{plural}{states}, {files} files, {mb:.1} MB compressed, into {}/ (manifest.json lists them)",
        dir.display()
    )
}

/// Print an MCP tool's result: each text as it is, and each image saved in `save_images` (or a note that it can be),
/// or with `json` the whole result. Exits 1 when the tool refused the call.
fn print_tool_result(result: &serde_json::Value, json: bool, save_images: Option<&Path>) -> Result<()> {
    if json {
        if let Some(dir) = save_images {
            save_tool_images(result, dir)?;
        }
        println!("{}", serde_json::to_string_pretty(result)?);
    } else {
        let saved = match save_images {
            Some(dir) => save_tool_images(result, dir)?,
            None => vec![],
        };
        let mut images = 0;
        for item in result["content"].as_array().into_iter().flatten() {
            match item["type"].as_str() {
                Some("text") => println!("{}", readable(item["text"].as_str().unwrap_or_default())),
                Some("image") => {
                    match saved.get(images) {
                        Some(path) => println!("  saved {}", path.display()),
                        None => println!("  (an image: --save-images DIR saves it)"),
                    }
                    images += 1;
                }
                _ => {}
            }
        }
    }
    if result["isError"] == true {
        std::process::exit(1);
    }
    Ok(())
}

/// A tool's text as it is, or indented when it's a JSON object or array (`list_builds` and `get_build` send theirs on one
/// line).
fn readable(text: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) if value.is_object() || value.is_array() => {
            serde_json::to_string_pretty(&value).unwrap_or_else(|_| text.to_string())
        }
        _ => text.to_string(),
    }
}

/// Save a tool result's images in `dir`, each named by its number and the text before it ("Page 2 (changed), diff:"
/// becomes `02-page-2-changed-diff.png`). Returns their paths in order.
fn save_tool_images(result: &serde_json::Value, dir: &Path) -> Result<Vec<PathBuf>> {
    use base64::Engine as _;
    let mut paths = vec![];
    let mut label = String::new();
    for item in result["content"].as_array().into_iter().flatten() {
        match item["type"].as_str() {
            Some("text") => label = item["text"].as_str().unwrap_or_default().to_string(),
            Some("image") => {
                std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
                let ext = if item["mimeType"] == "image/jpeg" { "jpg" } else { "png" };
                let name = image_file_name(paths.len() + 1, &label, ext);
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(item["data"].as_str().unwrap_or_default())
                    .context("reading an image from the result")?;
                let path = dir.join(name);
                std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
                paths.push(path);
                label.clear();
            }
            _ => {}
        }
    }
    Ok(paths)
}

/// `02-page-2-changed-diff.png` for the second image after "Page 2 (changed), diff:". A long text (not a label) gives
/// just the number.
fn image_file_name(number: usize, label: &str, ext: &str) -> String {
    let slug: String = if label.len() > 120 { String::new() } else { label.to_ascii_lowercase() }
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    if slug.is_empty() { format!("{number:02}.{ext}") } else { format!("{number:02}-{slug}.{ext}") }
}

/// The exit status when a build can't be compared because its organization is out of credits.
const BLOCKED: i32 = 4;

fn main() {
    if let Err(e) = run() {
        eprintln!("visualci: {e:#}");
        std::process::exit(2);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    client::set_verbose(cli.verbose);
    match cli.command {
        Command::Fingerprint { files } => {
            for file in files {
                let value = fingerprint(&file)?;
                println!("{}", serde_json::to_string(&json!({ "file": file, "fingerprint": value }))?);
            }
        }
        Command::Diff { base, head, threshold, ignore_anti_aliasing, overlay } => {
            let base = image::open(&base).with_context(|| format!("reading {}", base.display()))?.to_rgba8();
            let head = image::open(&head).with_context(|| format!("reading {}", head.display()))?.to_rgba8();
            let (result, overlay_image) = diff(&base, &head, DiffOptions { threshold, ignore_anti_aliasing });
            if let Some(path) = overlay {
                overlay_image.save(&path).with_context(|| format!("writing {}", path.display()))?;
            }
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::CompareRuns { first, second } => {
            if !compare_runs(&first, &second)? {
                std::process::exit(1);
            }
        }
        Command::Build(BuildCommand::Create { options, connection }) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let build = create_build(&client, &options)?;
            eprintln!("Build #{} for {}: {}", build.number, build.project, build.url);
            if let Some(message) = build.blocked_message() {
                eprintln!("visualci: {message}");
            }
            println!("{}", build.id);
        }
        Command::Build(BuildCommand::Finalize {
            build,
            shard,
            wait,
            timeout,
            allow_empty,
            empty_reason,
            connection,
        }) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let id = build_id(build)?;
            let mut build = client.finalize(&id, shard, allow_empty, empty_reason.as_deref())?;
            if wait {
                build = client.wait(&id, Duration::from_secs(timeout))?;
            }
            print_build(&client, &build)?;
            if build.blocked_message().is_some() {
                std::process::exit(BLOCKED);
            }
            if wait {
                std::process::exit(match build.passed {
                    Some(true) => 0,
                    Some(false) => 1,
                    None => 3,
                });
            }
        }
        Command::Config(ConfigCommand::Check { file }) => {
            let path = match file.or_else(|| std::env::var_os("VISUALCI_CONFIG").map(PathBuf::from)) {
                Some(f) => f,
                None => config_file::find(&std::env::current_dir()?)
                    .with_context(|| format!("no {} found here or above", visualci_core::config::FILE_NAMES[0]))?,
            };
            match config_file::load(&path) {
                Ok(config) => {
                    eprintln!("{} is valid", path.display());
                    println!("{}", serde_json::to_string_pretty(&config)?);
                    warn_unmatched_rules(&config_file::Found { path, config });
                }
                Err(e) => {
                    eprintln!("visualci: {e:#}");
                    std::process::exit(1);
                }
            }
        }
        Command::Login { no_browser, connection } => login(&Client::api_url(connection.api_url), no_browser)?,
        Command::Logout { connection } => {
            let api = Client::api_url(connection.api_url);
            if credentials::delete(&api)? {
                eprintln!("Signed out of {api}. The token still works until you delete it on your account page.");
            } else {
                eprintln!("No token kept for {api}.");
            }
        }
        Command::Config(ConfigCommand::Schema) => {
            println!("{}", serde_json::to_string_pretty(&visualci_core::config::Config::json_schema())?);
        }
        Command::Build(BuildCommand::List { waiting, branch, limit, json, connection }) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let mut args = json!({ "branch": branch, "limit": limit });
            if waiting {
                args["waiting_for_review"] = json!(true);
            }
            print_tool_result(&client.tool("list_builds", without_nulls(args))?, json, None)?;
        }
        Command::Build(BuildCommand::Show { build, all, offset, limit, json, connection }) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let args = json!({ "build": build, "include_unchanged": all, "offset": offset, "limit": limit });
            print_tool_result(&client.tool("get_build", without_nulls(args))?, json, None)?;
        }
        Command::Build(BuildCommand::Snapshot {
            build,
            name,
            platform,
            pages,
            images,
            crop,
            max_width,
            against,
            save_images,
            json,
            connection,
        }) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let args = json!({
                "build": build, "name": name, "platform": platform,
                "pages": if pages.is_empty() { None } else { Some(pages) },
                "images": images, "crop": crop, "max_width": max_width, "against": against,
            });
            print_tool_result(&client.tool("get_snapshot", without_nulls(args))?, json, save_images.as_deref())?;
        }
        Command::Build(BuildCommand::Download { build, state, sides, glob, out, timeout, json, connection }) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let filter = json!({
                "state": state,
                "sides": if sides.is_empty() { None } else { Some(sides) },
                "glob": glob,
            });
            let download = client.download(&build, &without_nulls(filter), Duration::from_secs(timeout))?;
            let url = download["url"].as_str().context("the ready download has no URL")?;
            let dir = out.unwrap_or_else(|| PathBuf::from(format!("visualci-build-{}", build.trim_start_matches('#'))));
            let files = client.unpack_download(url, &dir)?;
            if json {
                let mut shown = download.clone();
                shown["dir"] = json!(dir);
                shown["written"] = json!(files);
                println!("{}", serde_json::to_string_pretty(&shown)?);
            } else {
                println!("{}", download_summary(&download, &dir, files.len()));
            }
        }
        Command::Build(BuildCommand::Review { build, action, snapshots, only, comment, json, connection }) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let args = json!({
                "build": build, "action": action, "only": only, "comment": comment,
                "snapshots": if snapshots.is_empty() { None } else { Some(snapshots) },
            });
            print_tool_result(&client.tool("review", without_nulls(args))?, json, None)?;
        }
        Command::Build(BuildCommand::Status { build, connection }) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let build = client.build(&build_id(build)?)?;
            println!("{}", serde_json::to_string_pretty(&build)?);
        }
        Command::Upload { paths, manifest, build, allow_empty, snapshot, connection } => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let mut snapshots = if paths.is_empty() && manifest.is_none() {
                configured_uploads(&snapshot)?
            } else {
                snapshots_for(&paths, &snapshot)?
            };
            if let Some(manifest) = manifest {
                snapshots.extend(read_manifest(&manifest)?);
            }
            client::check_unique(&snapshots)?;
            if snapshots.is_empty() {
                if !allow_empty {
                    bail!(
                        "nothing to upload: no snapshot files in {}. Check the paths (or visualci.yml's uploads), or \
                         pass --allow-empty when that's expected",
                        describe_paths(&paths)
                    );
                }
                eprintln!("visualci: nothing to upload (--allow-empty)");
                return Ok(());
            }
            let id = build_id(build)?;
            // Only a failed send closes the build: one upload of several finding nothing (above) leaves it open.
            closing_on_error(&client, &id, || send_snapshots(&client, &id, &snapshots))?;
        }
        Command::Compare { names, platform, build, wait, timeout, json, connection } => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let id = build_id(build)?;
            let wanted: Vec<(String, String)> = names.into_iter().map(|n| (n, platform.clone())).collect();
            let deadline = std::time::Instant::now() + Duration::from_secs(timeout);
            let results = loop {
                let results = client.compare(&id, &wanted)?;
                let pending = results.iter().any(|r| r["state"] == "pending");
                if !wait || !pending || std::time::Instant::now() >= deadline {
                    break results;
                }
                std::thread::sleep(Duration::from_millis(500));
            };
            let mut failed = false;
            for r in &results {
                let state = r["state"].as_str().unwrap_or("");
                if json {
                    println!("{}", serde_json::to_string(r)?);
                }
                if matches!(state, "changed" | "added" | "failed") {
                    failed = true;
                    if !json {
                        let env = r["environment"].as_str().filter(|e| !e.is_empty());
                        let env = env.map(|e| format!(" ({e})")).unwrap_or_default();
                        println!(
                            "{}{env} {state}: {}",
                            r["name"].as_str().unwrap_or(""),
                            r["url"].as_str().unwrap_or("")
                        );
                    }
                }
            }
            if results.len() < wanted.len() {
                eprintln!("visualci: {} of the names aren't in the build", wanted.len() - results.len());
                std::process::exit(2);
            }
            let pending = results.iter().any(|r| r["state"] == "pending");
            std::process::exit(if failed {
                1
            } else if pending {
                3
            } else {
                0
            });
        }
        Command::Fail { name, message, message_file, kind, platform, build, connection } => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let message = match (message, message_file) {
                (Some(m), _) => m,
                (None, Some(f)) => std::fs::read_to_string(&f).with_context(|| format!("reading {}", f.display()))?,
                (None, None) => bail!("give --message or --message-file"),
            };
            // The server keeps the message's first 16 KB: a stack trace's top is the part that matters.
            let message = truncate_bytes(message.trim(), 16 * 1024).to_string();
            if message.is_empty() {
                bail!("the message is empty: say what went wrong");
            }
            let s = Snapshot {
                name,
                platform,
                path: PathBuf::new(),
                threshold: None,
                engine: None,
                format: None,
                content: None,
                ignore: None,
                error: Some(message),
                kind,
            };
            client.add_snapshots(&build_id(build)?, std::slice::from_ref(&s))?;
            eprintln!("{} reported as failed", s.name);
        }
        Command::Snapshot { name, file, build, snapshot, connection } => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let s = Snapshot {
                name: format!("{}{name}", snapshot.prefix),
                platform: snapshot.platform,
                path: file,
                threshold: snapshot.threshold,
                engine: snapshot.engine,
                format: snapshot.format,
                content: None,
                ignore: None,
                error: None,
                kind: None,
            };
            let (_, uploaded) = client.add_snapshots(&build_id(build)?, &[s])?;
            eprintln!("1 snapshot, {uploaded} uploaded");
        }
        Command::Test { command, upload, no_wait, timeout, mut options, snapshot, connection } => {
            let client =
                Client::from_env(connection.api_url.clone(), connection.token.clone(), connection.project.clone())?;
            // A local run usually runs some of the tests: what it didn't send isn't removed.
            let local =
                options.mode.as_deref() == Some("local") || (options.mode.is_none() && !client::running_in_ci());
            options.subset |= local;
            let build = create_build(&client, &options)?;
            eprintln!("Build #{} for {}: {}", build.number, build.project, build.url);
            if let Some(message) = build.blocked_message() {
                eprintln!("visualci: {message}");
            }
            let (status, mut build) = closing_on_error(&client, &build.id, || {
                let status = {
                    let _alive = KeepAlive::start(&client, &build.id);
                    run_tests(&command, &build.id, if local { "local" } else { "ci" }, &connection)?
                };
                if upload {
                    let snapshots = configured_uploads(&snapshot)?;
                    client::check_unique(&snapshots)?;
                    if !snapshots.is_empty() {
                        send_snapshots(&client, &build.id, &snapshots)?;
                    }
                }
                // Finalized whatever happened to the tests: a run that sent nothing (it failed before any snapshot)
                // too.
                Ok((status, client.finalize(&build.id, None, true, None)?))
            })?;
            if !no_wait {
                build = client.wait(&build.id, Duration::from_secs(timeout))?;
            }
            print_build(&client, &build)?;
            std::process::exit(test_exit_code(status, &build, no_wait));
        }
        Command::Release { version, connection } => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
            let version = version.or_else(|| ci::tag(&env)).or_else(git_tag).ok_or_else(|| {
                anyhow::anyhow!(
                    "name the version (visualci release v2.0.0): no CI tag, and the commit has no tag of its own"
                )
            })?;
            let context = client::git_context(None);
            let params = json!({
                "version": version, "commit": context["commit"], "parent_commits": context["parent_commits"],
            });
            let recorded = client.record_version(&params)?;
            eprintln!(
                "Version {} at {}: {}",
                recorded["label"].as_str().unwrap_or(&version),
                recorded["commit"].as_str().unwrap_or_default(),
                recorded["manifest"].as_str().unwrap_or_default()
            );
        }
        Command::Publish { paths, environment, snapshot, name, timeout, connection } => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            // The gallery's groups come from visualci.yml, sent with the build: without them nothing is published.
            let found = config_file::discover()?;
            let config = found.as_ref().map(|f| &f.config);
            if config.and_then(|c| c.gallery.as_ref()).is_none() {
                bail!(
                    "nothing would be published: visualci.yml has no gallery section (see \
                     https://visualci.com/docs/gallery/without-ci/)"
                );
            }
            let environment = environment.unwrap_or_else(|| publish_environment(config));
            let snapshots = snapshots_for(&paths, &snapshot)?;
            client::check_unique(&snapshots)?;
            if snapshots.is_empty() {
                bail!("nothing to publish: no images or snapshot files in {}", describe_paths(&paths));
            }
            let options = BuildOptions {
                mode: Some("ci".to_string()),
                name,
                shards: 1,
                subset: false,
                nonce: None,
                environment: Some(environment.clone()),
            };
            let mut context = client::git_context(Some(&environment));
            outside_git(&mut context, &snapshots)?;
            let build = create_build_from(&client, &options, context)?;
            eprintln!("Build #{} for {} ({environment}): {}", build.number, build.project, build.url);
            closing_on_error(&client, &build.id, || {
                send_snapshots(&client, &build.id, &snapshots)?;
                client.finalize(&build.id, None, false, None)
            })?;
            let build = client.wait_processed(&build.id, Duration::from_secs(timeout))?;
            print_build(&client, &build)?;
            if build.blocked_message().is_some() {
                std::process::exit(BLOCKED);
            }
            if build.review_state == "pending" {
                eprintln!("Review and approve it to publish: {}", build.url);
            }
            std::process::exit(match (build.state.as_str(), build.conclusion.as_deref()) {
                ("failed", _) => 1,
                (_, None) => 3,
                _ => 0,
            });
        }
        Command::Check { paths, snapshot, name, timeout, connection } => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let options = BuildOptions {
                mode: Some("local".to_string()),
                name,
                shards: 1,
                subset: true,
                nonce: None,
                environment: None,
            };
            let build = create_build(&client, &options)?;
            closing_on_error(&client, &build.id, || {
                let snapshots = snapshots_for(&paths, &snapshot)?;
                client::check_unique(&snapshots)?;
                if snapshots.is_empty() {
                    bail!("nothing to check: no snapshot files in {}", describe_paths(&paths));
                }
                send_snapshots(&client, &build.id, &snapshots)?;
                eprintln!("waiting for build #{}", build.number);
                client.finalize(&build.id, None, false, None)
            })?;
            let build = client.wait(&build.id, Duration::from_secs(timeout))?;
            print_build(&client, &build)?;
            if build.blocked_message().is_some() {
                std::process::exit(BLOCKED);
            }
            std::process::exit(match build.conclusion.as_deref() {
                Some("unchanged") => 0,
                Some(_) => 1,
                None => 3,
            });
        }
    }
    Ok(())
}

/// While it lives, tells the server every few minutes that this command is still working on the build (sc-8896), so a
/// test suite that runs longer than the project's receive timeout before sending anything isn't closed as timed out.
/// Best effort: a failed call is tried again at the next tick. Stops when dropped.
struct KeepAlive {
    stop: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl KeepAlive {
    /// Every 5 minutes: well inside the shortest timeout (10 minutes).
    const EVERY: Duration = Duration::from_secs(300);

    fn start(client: &Client, build_id: &str) -> Self {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let (client, id) = (client.clone(), build_id.to_string());
        let thread = std::thread::spawn(move || {
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(Self::EVERY) {
                let _ = client.alive(&id);
            }
        });
        Self { stop: Some(stop), thread: Some(thread) }
    }
}

impl Drop for KeepAlive {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Run `work` on a build this command created or sends to; when it fails, close the build as failed with the error
/// (sc-8896), so the build and its check say what went wrong now instead of waiting for the project's timeout. Best
/// effort: when closing fails too, the timeout still catches the build. Returns `work`'s own result.
fn closing_on_error<T>(client: &Client, build_id: &str, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let result = work();
    if let Err(e) = &result
        && let Err(closing) = client.abort(build_id, &without_query_strings(&format!("{e:#}")))
    {
        eprintln!("visualci: couldn't close the build ({closing:#}); it times out on its own");
    }
    result
}

/// `message` with each URL's query string and fragment cut off: an error from an upload can name a presigned storage URL,
/// whose signature mustn't be kept on the build where the project's members read it.
fn without_query_strings(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(at) = rest.find("://") {
        let start = rest[..at]
            .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '+' && c != '-' && c != '.')
            .map_or(0, |i| i + 1);
        let end = rest[at..].find(char::is_whitespace).map_or(rest.len(), |i| at + i);
        let url = &rest[start..end];
        out.push_str(&rest[..start]);
        match url.find(['?', '#']) {
            Some(cut) => {
                out.push_str(&url[..cut]);
                out.push_str(&url[cut..cut + 1]);
                out.push('…');
                if let Some(close) = url[cut..].find([')', '"', '\'', ']', '>']) {
                    out.push_str(&url[cut + close..]);
                }
            }
            None => out.push_str(url),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Run the test command with VISUALCI_BUILD_ID and VISUALCI_MODE (`local` or `ci`, as the build was created: test
/// helpers fail a test on its changes in a local run, and leave them to review in CI) in its environment, with the
/// connection's options when given on the command line, and return its exit status: its code, or 128 + the signal that ended it. While it runs this process
/// ignores Ctrl-C (the command, in the same process group, still gets it), so an interrupted run is still finalized.
fn run_tests(command: &[String], build_id: &str, mode: &str, connection: &Connection) -> Result<i32> {
    let (program, args) = command.split_first().context("give the test command after --")?;
    let mut child = std::process::Command::new(program);
    child.args(args).env("VISUALCI_BUILD_ID", build_id).env("VISUALCI_MODE", mode);
    if let Some(url) = &connection.api_url {
        child.env("VISUALCI_API_URL", url);
    }
    if let Some(token) = &connection.token {
        child.env("VISUALCI_TOKEN", token);
    }
    if let Some(project) = &connection.project {
        child.env("VISUALCI_PROJECT", project);
    }
    // Started before Ctrl-C is ignored here: an ignored signal stays ignored in a program started after, and the
    // tests must still stop on it.
    let mut child = child.spawn().with_context(|| format!("running {program}"))?;
    let _interrupts = IgnoreInterrupts::new();
    let status = child.wait().with_context(|| format!("running {program}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        if let Some(signal) = status.signal() {
            return Ok(128 + signal);
        }
    }
    Ok(status.code().unwrap_or(1))
}

/// `visualci test`'s exit code: the command's when it failed (the build is still finalized and printed); otherwise 4
/// when the organization is out of credits, else what the build says for CI (0 pass, 1 fail, 3 no result yet).
fn test_exit_code(status: i32, build: &client::Build, no_wait: bool) -> i32 {
    if status != 0 {
        return status;
    }
    if build.blocked_message().is_some() {
        return BLOCKED;
    }
    if no_wait {
        return 0;
    }
    match build.passed {
        Some(true) => 0,
        Some(false) => 1,
        None => 3,
    }
}

/// While it's alive, Ctrl-C (SIGINT) and SIGQUIT don't end this process; dropping it restores what they did before.
struct IgnoreInterrupts {
    #[cfg(unix)]
    previous: [(libc::c_int, libc::sighandler_t); 2],
}

impl IgnoreInterrupts {
    fn new() -> Self {
        #[cfg(unix)]
        {
            // SAFETY: setting a signal's disposition to SIG_IGN is async-signal-safe and touches no Rust state.
            let previous = [libc::SIGINT, libc::SIGQUIT].map(|sig| (sig, unsafe { libc::signal(sig, libc::SIG_IGN) }));
            Self { previous }
        }
        #[cfg(not(unix))]
        Self {}
    }
}

impl Drop for IgnoreInterrupts {
    fn drop(&mut self) {
        #[cfg(unix)]
        for (sig, handler) in self.previous {
            // SAFETY: restores the disposition saved in `new`.
            unsafe {
                libc::signal(sig, handler);
            }
        }
    }
}

/// From this many snapshots, a run first sends its manifest and group hashes (sc-8868), then only the groups that
/// changed. `VISUALCI_GROUPS=0` turns that off, `VISUALCI_GROUPS=1` turns it on for any size.
const GROUP_MIN: usize = 500;

/// Send snapshots to a build and say what happened. A large suite (`GROUP_MIN`) asks first which groups of names
/// match their baselines, and sends only the others: the server carries the matched ones forward, charged per group.
fn send_snapshots(client: &Client, build_id: &str, snapshots: &[Snapshot]) -> Result<()> {
    let snapshots = &client::empty_as_failed(snapshots);
    let grouped = match std::env::var("VISUALCI_GROUPS").as_deref() {
        Ok("0" | "false") => false,
        Ok("1" | "true") => true,
        _ => snapshots.len() >= GROUP_MIN,
    };
    if !grouped {
        let (registered, uploaded) = client.add_snapshots(build_id, snapshots)?;
        eprintln!("{registered} snapshots, {uploaded} uploaded");
        return Ok(());
    }
    let group_depth = config_file::discover().ok().flatten().and_then(|f| f.config.group_depth);
    // Failures have no file to hash: left out of the manifest, their groups no longer match, and they're always sent.
    let files: Vec<Snapshot> = snapshots.iter().filter(|s| s.error.is_none()).cloned().collect();
    let entries = client::timed(
        || format!("hashed {} snapshots for the group check", files.len()),
        || client::par_map(&files, |s| client::registration(s).and_then(|(params, _)| client::entry_of(&params))),
    )?;
    let check = client.check_groups(build_id, &entries, group_depth)?;
    if let Some(n) = check.same_as_build
        && files.len() == snapshots.len()
    {
        eprintln!("{} snapshots: nothing changed since build #{n}", snapshots.len());
        return Ok(());
    }
    let grouping = group_depth
        .map_or(visualci_core::manifest::Grouping::default(), |d| visualci_core::manifest::Grouping::Depth(d as usize));
    let changed: std::collections::HashSet<&str> = check.changed.iter().map(String::as_str).collect();
    let send: Vec<Snapshot> = snapshots
        .iter()
        .filter(|s| s.error.is_some() || changed.contains(grouping.key(&s.name).as_str()))
        .cloned()
        .collect();
    let (registered, uploaded) = if send.is_empty() { (0, 0) } else { client.add_snapshots(build_id, &send)? };
    eprintln!(
        "{} snapshots: {} of {} groups unchanged; {registered} sent, {uploaded} uploaded",
        snapshots.len(),
        check.unchanged.len(),
        check.unchanged.len() + check.changed.len()
    );
    Ok(())
}

/// The device-code sign-in: ask for a code pair, show the link and code, wait for the person to approve it in the
/// browser, then keep the personal access token it gives.
fn login(api: &str, no_browser: bool) -> Result<()> {
    let http = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("visualci-cli/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let host = std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|h| h.trim().to_string()))
        .or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this machine".to_string());
    let start: serde_json::Value = http
        .post(format!("{api}/api/v1/device/code"))
        .json(&json!({ "name": format!("visualci CLI on {host}") }))
        .send()?
        .error_for_status()?
        .json()?;
    let (device, code) = (start["device_code"].as_str().unwrap_or(""), start["user_code"].as_str().unwrap_or(""));
    let link = start["verification_uri_complete"].as_str().unwrap_or("");
    eprintln!("Open {link}\nand check the code there is {code}. Waiting for you to approve it...");
    if !no_browser {
        open_browser(link);
    }
    let interval = Duration::from_secs(start["interval"].as_u64().unwrap_or(3).max(1));
    let deadline = std::time::Instant::now() + Duration::from_secs(start["expires_in"].as_u64().unwrap_or(600));
    while std::time::Instant::now() < deadline {
        std::thread::sleep(interval);
        let got: serde_json::Value = match http
            .post(format!("{api}/api/v1/device/token"))
            .json(&json!({ "device_code": device }))
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
        {
            Ok(r) => r.json()?,
            Err(_) => continue, // A network blip: ask again.
        };
        match got["status"].as_str() {
            Some("approved") => {
                let token = got["token"].as_str().context("the server approved but sent no token")?;
                let place = credentials::save(api, token)?;
                eprintln!("Signed in as {}. The token is kept in {place}.", got["user"].as_str().unwrap_or("you"));
                return Ok(());
            }
            Some("pending") => {}
            Some("denied") => bail!("the sign-in was denied"),
            _ => bail!("the code expired; run visualci login again"),
        }
    }
    bail!("the code expired; run visualci login again")
}

/// Open a link in the person's browser, when there's one to open. Failing is fine: the link is printed.
fn open_browser(link: &str) {
    let opener = if cfg!(target_os = "macos") {
        Some("open")
    } else if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        Some("xdg-open")
    } else {
        None
    };
    if let Some(opener) = opener {
        let _ = std::process::Command::new(opener)
            .arg(link)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

fn create_build(client: &Client, options: &BuildOptions) -> Result<client::Build> {
    create_build_from(client, options, client::git_context(options.environment.as_deref()))
}

/// Screenshots published from a folder outside git (and outside CI) have no commit or branch: they go to the
/// project's default branch, under a commit made from the files, so publishing the same files again is the same commit.
fn outside_git(context: &mut serde_json::Value, snapshots: &[Snapshot]) -> Result<()> {
    if context["branch"] == "unknown" {
        // The server puts a folder's build on the project's default branch (and refuses any other build without one).
        context["branch"] = json!("");
        context["source"] = json!("folder");
    }
    if context["commit"] == "unknown" {
        let mut files: Vec<String> = Vec::with_capacity(snapshots.len());
        for s in snapshots {
            let bytes = match (&s.content, &s.error) {
                (Some(c), _) => c.clone(),
                (None, Some(e)) => e.clone().into_bytes(),
                (None, None) => std::fs::read(&s.path).with_context(|| format!("reading {}", s.path.display()))?,
            };
            files.push(format!("{}\0{}", s.name, visualci_core::sha256_hex(&bytes)));
        }
        files.sort();
        context["commit"] = json!(visualci_core::sha256_hex(files.join("\n").as_bytes())[..40]);
    }
    Ok(())
}

fn create_build_from(client: &Client, options: &BuildOptions, mut params: serde_json::Value) -> Result<client::Build> {
    let in_ci = client::running_in_ci();
    if options.mode.is_none() && !in_ci {
        eprintln!("visualci: local build (no CI detected; set VISUALCI_ENVIRONMENT=ci in CI)");
    }
    params["mode"] = json!(options.mode.clone().unwrap_or_else(|| (if in_ci { "ci" } else { "local" }).into()));
    params["name"] = json!(options.name);
    params["shard_total"] = json!(options.shards);
    params["subset"] = json!(options.subset);
    params["nonce"] = json!(options.nonce);
    // An invalid visualci.yml stops the build here, with the file's error, rather than running with other settings.
    let found = config_file::discover()?;
    if let Some(found) = &found {
        params["config"] = serde_json::to_value(&found.config)?;
    }
    let build = client.create_build(&params)?;
    for w in &build.warnings {
        eprintln!("visualci: warning: {w}");
    }
    if let Some(p) = found.as_ref().and_then(|f| f.config.project.as_deref())
        && p != build.project
    {
        eprintln!("visualci: warning: visualci.yml names project {p}, but the token is for {}", build.project);
    }
    Ok(build)
}

/// The snapshots the `uploads` in visualci.yml list, with paths relative to the file.
fn configured_uploads(options: &SnapshotOptions) -> Result<Vec<Snapshot>> {
    let found = config_file::discover()?
        .context("pass files or directories to upload, or list them under `uploads` in visualci.yml")?;
    uploads_of(&found, options)
}

fn uploads_of(found: &config_file::Found, options: &SnapshotOptions) -> Result<Vec<Snapshot>> {
    if found.config.uploads.is_empty() {
        bail!("{} has no `uploads`; pass files or directories to upload", found.path.display());
    }
    let mut out = Vec::new();
    for upload in &found.config.uploads {
        let path = found.dir().join(&upload.path);
        let options = SnapshotOptions {
            prefix: format!("{}{}", options.prefix, upload.prefix.as_deref().unwrap_or("")),
            from: upload.from.clone().or_else(|| options.from.clone()),
            format: upload.format.clone().or_else(|| options.format.clone()),
            keep_extension: upload.keep_extension || options.keep_extension,
            ..options.clone()
        };
        out.extend(snapshots_for(&[path], &options).with_context(|| format!("uploads: {}", upload.path))?);
    }
    Ok(out)
}

/// Warn about ignore rules whose globs match none of the snapshots the file's `uploads` would send. Globs match the
/// names VisualCI shows, which leave out the uploaded directory itself (`uploads: [{path: api}]` sends
/// `invoices/show`, not `api/invoices/show`).
fn warn_unmatched_rules(found: &config_file::Found) {
    let Some(rules) = found.config.ignore.as_deref().filter(|r| !r.is_empty()) else { return };
    if found.config.uploads.is_empty() {
        eprintln!(
            "note: ignore globs match snapshot names as VisualCI shows them; add `uploads` to check them against \
             your files here"
        );
        return;
    }
    let options = SnapshotOptions {
        prefix: String::new(),
        keep_extension: false,
        platform: String::new(),
        threshold: None,
        engine: None,
        format: None,
        from: None,
    };
    let names: Vec<String> = match uploads_of(found, &options) {
        Ok(snapshots) => snapshots.into_iter().map(|s| s.name).collect(),
        Err(e) => {
            eprintln!("note: couldn't list the files under `uploads` to check the ignore globs: {e:#}");
            return;
        }
    };
    for rule in rules {
        if !names.iter().any(|n| rule.applies_to(n)) {
            let example = names.first().map(|n| format!(" (for example {n:?})")).unwrap_or_default();
            eprintln!(
                "warning: the ignore rule for {:?} matches none of the {} snapshots under `uploads`{example}. Globs \
                 match snapshot names as VisualCI shows them, without the uploaded directory itself.",
                rule.snapshots,
                names.len()
            );
        }
    }
}

/// The paths an upload was given, for an error message.
fn describe_paths(paths: &[PathBuf]) -> String {
    if paths.is_empty() {
        return "visualci.yml's uploads".to_string();
    }
    paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
}

fn build_id(arg: Option<String>) -> Result<String> {
    arg.or_else(|| std::env::var("VISUALCI_BUILD_ID").ok()).context("pass --build or set VISUALCI_BUILD_ID")
}

fn snapshots_for(paths: &[PathBuf], options: &SnapshotOptions) -> Result<Vec<Snapshot>> {
    if let Some(f) = &options.format
        && Format::parse(f).is_none()
    {
        bail!("--format must be text, json or html");
    }
    if let Some(from) = &options.from {
        let framework = match from.as_str() {
            "auto" => None,
            other => Some(
                Framework::parse(other)
                    .with_context(|| format!("--from must be auto or one of {}", Framework::NAMES.join(", ")))?,
            ),
        };
        let found = client::collect_framework_snapshots(paths, framework, &options.prefix)?;
        if found.is_empty() {
            bail!("no snapshot files (.snap, .ambr) found");
        }
        return Ok(found
            .into_iter()
            .map(|f| Snapshot {
                name: f.name,
                platform: options.platform.clone(),
                path: f.file,
                threshold: None,
                engine: None,
                format: Some(options.format.clone().unwrap_or_else(|| f.format.as_str().to_string())),
                content: Some(f.content),
                ignore: None,
                error: None,
                kind: None,
            })
            .collect());
    }
    let (found, skipped) = client::collect(paths, &options.prefix, options.keep_extension)?;
    if !skipped.is_empty() {
        eprintln!("visualci: skipped {} files:", skipped.len());
        for (path, reason) in &skipped {
            eprintln!("  {}: {reason}", path.display());
        }
    }
    Ok(found
        .into_iter()
        .map(|(name, path)| Snapshot {
            name,
            platform: options.platform.clone(),
            path,
            threshold: options.threshold,
            engine: options.engine.clone(),
            format: options.format.clone(),
            content: None,
            ignore: None,
            error: None,
            kind: None,
        })
        .collect())
}

#[derive(serde::Deserialize)]
struct ManifestEntry {
    name: String,
    /// The file. Left out with `error`.
    #[serde(default)]
    path: Option<PathBuf>,
    /// The test crashed before writing the file: the snapshot is sent as failed with this message.
    #[serde(default)]
    error: Option<String>,
    /// A failure's kind (`document`, `image` or `text`).
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    platform: String,
    threshold: Option<f64>,
    engine: Option<String>,
    /// Text: `text`, `json` or `html`.
    format: Option<String>,
    /// Text: `{"json_paths": [...], "text_patterns": [...]}` to ignore in this snapshot only.
    #[serde(default)]
    ignore: Option<serde_json::Value>,
}

fn read_manifest(path: &Path) -> Result<Vec<Snapshot>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    // A JSON array, or JSON Lines (one entry per line, which test helpers append to from parallel processes). A later
    // entry with the same name and platform replaces an earlier one.
    let entries: Vec<ManifestEntry> = if text.trim_start().starts_with('[') {
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?
    } else {
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .enumerate()
            .map(|(i, l)| serde_json::from_str(l).with_context(|| format!("{}:{}", path.display(), i + 1)))
            .collect::<Result<_>>()?
    };
    let mut index = std::collections::HashMap::new();
    let mut deduped: Vec<ManifestEntry> = Vec::new();
    for e in entries {
        let key = (e.name.clone(), e.platform.clone());
        match index.get(&key) {
            Some(&i) => deduped[i] = e,
            None => {
                index.insert(key, deduped.len());
                deduped.push(e);
            }
        }
    }
    deduped
        .into_iter()
        .enumerate()
        .map(|(i, e)| {
            let path = match (e.path, &e.error) {
                (Some(_), Some(_)) => bail!("{} entry {}: give either path or error, not both", path.display(), i + 1),
                (None, None) => {
                    bail!("{} entry {}: give the file's path, or error when it wasn't made", path.display(), i + 1)
                }
                (path, _) => path.unwrap_or_default(),
            };
            Ok(Snapshot {
                name: e.name,
                platform: e.platform,
                path,
                threshold: e.threshold,
                engine: e.engine,
                format: e.format,
                content: None,
                ignore: e.ignore,
                error: e.error,
                kind: e.kind,
            })
        })
        .collect()
}

/// The commit's own tag, when it has exactly one name: `git describe --exact-match --tags`.
fn git_tag() -> Option<String> {
    let out = std::process::Command::new("git").args(["describe", "--exact-match", "--tags", "HEAD"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|t| !t.is_empty())
}

/// The environment `publish` sends to when none is given: the gallery's in visualci.yml, else `ci`.
fn publish_environment(config: Option<&visualci_core::config::Config>) -> String {
    config
        .and_then(|c| c.gallery.as_ref())
        .map_or(visualci_core::config::GALLERY_ENVIRONMENT, visualci_core::config::Gallery::environment)
        .to_string()
}

fn print_build(client: &Client, build: &client::Build) -> Result<()> {
    eprintln!(
        "Build #{} ({}): {} {}{}",
        build.number,
        build.project,
        build.state,
        build.conclusion.as_deref().unwrap_or(""),
        if build.review_state == "pending" { ", waiting for review" } else { "" }
    );
    for w in &build.warnings {
        eprintln!("warning: {w}");
    }
    match build.blocked_message() {
        Some(message) => eprintln!("blocked: {message}"),
        None => {
            if let Some(e) = &build.error {
                eprintln!("error: {e}");
            }
        }
    }
    if build.conclusion.as_deref() == Some("changes") || build.conclusion.as_deref() == Some("failed") {
        let list = client.snapshots(&build.id, "changes")?;
        for s in list["snapshots"].as_array().into_iter().flatten() {
            eprintln!("  {:8} {}", s["state"].as_str().unwrap_or(""), s["name"].as_str().unwrap_or(""));
        }
        let failed = client.snapshots(&build.id, "failed")?;
        for s in failed["snapshots"].as_array().into_iter().flatten() {
            eprintln!("  failed   {}: {}", s["name"].as_str().unwrap_or(""), s["error"].as_str().unwrap_or(""));
        }
    }
    eprintln!("{}", build.url);
    Ok(())
}

fn fingerprint(file: &Path) -> Result<serde_json::Value> {
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    if bytes.starts_with(b"%PDF") {
        Ok(serde_json::to_value(pdf::fingerprint_bytes(&bytes))?)
    } else {
        Ok(json!({ "image": visualci_core::image_hash::fingerprint_bytes(&bytes)? }))
    }
}

fn pdfs_in(dir: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            out.insert(path.file_name().unwrap_or_default().to_string_lossy().into_owned(), path);
        }
    }
    Ok(out)
}

fn compare_runs(first: &Path, second: &Path) -> Result<bool> {
    let a = pdfs_in(first)?;
    let b = pdfs_in(second)?;
    let (mut same_bytes, mut same_drawn, mut differ, mut fonts_only, mut unparsed) =
        (0, 0, Vec::new(), Vec::new(), Vec::new());
    for (name, path_a) in &a {
        let Some(path_b) = b.get(name) else {
            println!("only in {}: {name}", first.display());
            continue;
        };
        let fa = pdf::fingerprint_file(path_a)?;
        let fb = pdf::fingerprint_file(path_b)?;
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
fn fonts_differ_only(a: &Path, b: &Path) -> bool {
    let without = |p: &Path| std::fs::read(p).ok().and_then(|bytes| pdf::fingerprint_without_font_programs(&bytes));
    matches!((without(a), without(b)), (Some(x), Some(y)) if x == y)
}

/// The longest start of `text` that fits in `max` bytes, cut at a character boundary.
fn truncate_bytes(text: &str, max: usize) -> &str {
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
    use serde_json::json;

    fn snapshot(name: &str, content: &[u8]) -> crate::Snapshot {
        crate::Snapshot {
            name: name.to_string(),
            platform: "laptop".to_string(),
            path: format!("screenshots/{name}.png").into(),
            threshold: None,
            engine: None,
            format: None,
            content: Some(content.to_vec()),
            ignore: None,
            error: None,
            kind: None,
        }
    }

    #[test]
    fn a_folder_outside_git_publishes_to_the_default_branch_under_its_files_hash() {
        let outside = || json!({ "commit": "unknown", "branch": "unknown" });
        let (a, b) = (snapshot("billing/1440-light", b"one"), snapshot("billing/1440-dark", b"two"));
        let mut first = outside();
        super::outside_git(&mut first, &[a.clone(), b.clone()]).unwrap();
        // The server takes an empty branch as the project's default branch.
        assert_eq!(first["branch"], "");
        assert_eq!(first["source"], "folder");
        let commit = first["commit"].as_str().unwrap();
        assert_eq!(commit.len(), 40);
        assert!(commit.chars().all(|c| c.is_ascii_hexdigit()));
        // The same files in any order are the same commit; other content is another.
        let mut again = outside();
        super::outside_git(&mut again, &[b.clone(), a.clone()]).unwrap();
        assert_eq!(again["commit"], first["commit"]);
        let mut changed = outside();
        super::outside_git(&mut changed, &[a, snapshot("billing/1440-dark", b"three")]).unwrap();
        assert_ne!(changed["commit"], first["commit"]);
        // Inside git (or with VISUALCI_BRANCH and VISUALCI_COMMIT), nothing changes.
        let mut git = json!({ "commit": "abc123", "branch": "main" });
        super::outside_git(&mut git, &[]).unwrap();
        assert_eq!(git, json!({ "commit": "abc123", "branch": "main" }));
    }

    #[test]
    fn an_abort_message_keeps_no_query_strings() {
        assert_eq!(
            super::without_query_strings(
                "uploading page 3: error sending request for url (https://r2.example.com/b/x.png?X-Amz-Signature=abc&y=1): timed out"
            ),
            "uploading page 3: error sending request for url (https://r2.example.com/b/x.png?…): timed out"
        );
        assert_eq!(super::without_query_strings("no url here"), "no url here");
        assert_eq!(super::without_query_strings("see https://visualci.com/docs#x"), "see https://visualci.com/docs#…");
        assert_eq!(super::without_query_strings("at http://h/p ok"), "at http://h/p ok");
    }

    #[test]
    fn a_download_summary_counts_snapshots_by_state() {
        let download =
            json!({"bytes": 4_200_000, "summary": {"snapshots": 12, "by_state": {"added": 2, "changed": 10}}});
        assert_eq!(
            download_summary(&download, Path::new("visualci-build-7"), 37),
            "12 snapshots (2 added, 10 changed), 37 files, 4.2 MB compressed, into visualci-build-7/ (manifest.json \
             lists them)"
        );
    }

    #[test]
    fn publish_sends_to_the_gallerys_environment_else_ci() {
        use visualci_core::config::Config;
        assert_eq!(publish_environment(None), "ci");
        let plain = Config::from_json(&serde_json::json!({ "project": "acme/web" })).unwrap();
        assert_eq!(publish_environment(Some(&plain)), "ci");
        let laptop = Config::from_json(&serde_json::json!({ "gallery": {
            "environment": "laptop", "groups": [{ "name": "Web", "include": ["web/**"] }],
        } }))
        .unwrap();
        assert_eq!(publish_environment(Some(&laptop)), "laptop");
    }
    use super::*;

    #[test]
    fn a_manifest_entry_with_an_error_and_no_path_is_a_failure() {
        let dir = std::env::temp_dir().join(format!("visualci-manifest-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("manifest.jsonl");
        std::fs::write(
            &manifest,
            "{\"name\": \"invoices/acme\", \"path\": \"acme.pdf\"}\n{\"name\": \"invoices/globex\", \"error\": \"boom\", \"kind\": \"document\"}\n",
        )
        .unwrap();
        let snapshots = read_manifest(&manifest).unwrap();
        assert_eq!(snapshots[0].error, None);
        assert_eq!(snapshots[0].path, PathBuf::from("acme.pdf"));
        assert_eq!((snapshots[1].error.as_deref(), snapshots[1].kind.as_deref()), (Some("boom"), Some("document")));

        std::fs::write(&manifest, "{\"name\": \"a\", \"path\": \"a.pdf\", \"error\": \"boom\"}\n").unwrap();
        assert!(format!("{:#}", read_manifest(&manifest).unwrap_err()).contains("not both"));
        std::fs::write(&manifest, "{\"name\": \"a\"}\n").unwrap();
        assert!(format!("{:#}", read_manifest(&manifest).unwrap_err()).contains("give the file's path"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_long_message_is_cut_at_a_character() {
        assert_eq!(truncate_bytes("héllo", 2), "h");
        assert_eq!(truncate_bytes("héllo", 3), "hé");
        assert_eq!(truncate_bytes("hi", 10), "hi");
    }

    #[test]
    fn names_saved_images_by_their_label() {
        assert_eq!(
            image_file_name(2, "Page 2 (changed), diff, cropped to the changes:", "png"),
            "02-page-2-changed-diff-cropped-to-the-changes.png"
        );
        assert_eq!(image_file_name(1, "", "jpg"), "01.jpg");
        assert_eq!(image_file_name(3, &"x".repeat(200), "png"), "03.png");
    }

    #[test]
    fn saves_a_results_images_in_order() {
        use base64::Engine as _;
        let dir = std::env::temp_dir().join(format!("visualci-cli-test-{}", std::process::id()));
        let png = base64::engine::general_purpose::STANDARD.encode(b"png bytes");
        let result = json!({ "content": [
            { "type": "text", "text": "{\"name\": \"receipt.pdf\"}" },
            { "type": "text", "text": "Page 1 (changed), base:" },
            { "type": "image", "data": png, "mimeType": "image/png" },
            { "type": "text", "text": "Page 1 (changed), head:" },
            { "type": "image", "data": png, "mimeType": "image/jpeg" },
        ] });
        let paths = save_tool_images(&result, &dir).unwrap();
        let names: Vec<_> = paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["01-page-1-changed-base.png", "02-page-1-changed-head.jpg"]);
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"png bytes");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn indents_json_text() {
        assert_eq!(readable(r#"{"a":1}"#), "{\n  \"a\": 1\n}");
        assert_eq!(readable("Page 1 (changed), base:"), "Page 1 (changed), base:");
    }

    fn build(passed: Option<bool>, blocked: bool) -> client::Build {
        serde_json::from_value(json!({
            "id": "b", "number": 1, "project": "acme/web", "state": "completed", "review_state": "none",
            "conclusion": null, "ci_mode": "review", "passed": passed, "stats": {}, "error": null, "url": "u",
            "blocked": if blocked { json!({ "message": "Out of credits", "resolved": false }) } else { json!(null) },
        }))
        .unwrap()
    }

    #[test]
    fn test_exits_with_the_commands_failure_first() {
        assert_eq!(test_exit_code(101, &build(Some(true), false), false), 101);
        assert_eq!(test_exit_code(0, &build(Some(true), false), false), 0);
        assert_eq!(test_exit_code(0, &build(Some(false), false), false), 1);
        assert_eq!(test_exit_code(0, &build(None, false), false), 3);
        assert_eq!(test_exit_code(0, &build(None, false), true), 0);
        assert_eq!(test_exit_code(0, &build(Some(true), true), false), BLOCKED);
    }

    #[cfg(unix)]
    #[test]
    fn runs_the_test_command_with_the_build() {
        let connection = Connection { api_url: None, token: None, project: Some("acme/web".into()) };
        let sh = |script: &str| vec!["sh".to_string(), "-c".to_string(), script.to_string()];
        let ok =
            r#"[ "$VISUALCI_BUILD_ID" = b-1 ] && [ "$VISUALCI_MODE" = local ] && [ "$VISUALCI_PROJECT" = acme/web ]"#;
        assert_eq!(run_tests(&sh(ok), "b-1", "local", &connection).unwrap(), 0);
        assert_eq!(run_tests(&sh(r#"[ "$VISUALCI_MODE" = ci ]"#), "b-1", "ci", &connection).unwrap(), 0);
        assert_eq!(run_tests(&sh("exit 7"), "b-1", "local", &connection).unwrap(), 7);
        // Interrupted: 128 + SIGINT, and this process is still here to finalize. The command itself still stops on
        // Ctrl-C (an ignored SIGINT would leave it running).
        assert_eq!(run_tests(&sh("kill -INT $$; sleep 5"), "b-1", "local", &connection).unwrap(), 130);
    }

    #[test]
    fn leaves_out_null_arguments() {
        assert_eq!(without_nulls(json!({ "build": "12", "only": null })), json!({ "build": "12" }));
    }
}
