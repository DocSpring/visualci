//! `visualci`: VisualCI's command-line client.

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
}

#[derive(Args, Clone)]
struct SnapshotOptions {
    /// Added before every snapshot name.
    #[arg(long, default_value = "")]
    prefix: String,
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
        /// themselves. `ignore` (`{"json_paths": [...], "text_patterns": [...]}`) applies to that snapshot only.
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

/// The exit status when a build can't be compared because its organization is out of credits.
const BLOCKED: i32 = 4;

fn main() {
    if let Err(e) = run() {
        eprintln!("visualci: {e:#}");
        std::process::exit(2);
    }
}

fn run() -> Result<()> {
    match Cli::parse().command {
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
        Command::Build(BuildCommand::Finalize { build, shard, wait, timeout, allow_empty, connection }) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let id = build_id(build)?;
            let mut build = client.finalize(&id, shard, allow_empty)?;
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
            let (registered, uploaded) = client.add_snapshots(&build_id(build)?, &snapshots)?;
            eprintln!("{registered} snapshots, {uploaded} uploaded");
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
            };
            let (_, uploaded) = client.add_snapshots(&build_id(build)?, &[s])?;
            eprintln!("1 snapshot, {uploaded} uploaded");
        }
        Command::Check { paths, snapshot, name, timeout, connection } => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let options = BuildOptions { mode: Some("local".to_string()), name, shards: 1, subset: true, nonce: None };
            let build = create_build(&client, &options)?;
            let snapshots = snapshots_for(&paths, &snapshot)?;
            if snapshots.is_empty() {
                bail!("nothing to check: no snapshot files in {}", describe_paths(&paths));
            }
            let (registered, uploaded) = client.add_snapshots(&build.id, &snapshots)?;
            eprintln!("{registered} snapshots, {uploaded} uploaded; waiting for build #{}", build.number);
            client.finalize(&build.id, None, false)?;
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
    let mut params = client::git_context();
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
            })
            .collect());
    }
    let (found, skipped) = client::collect(paths, &options.prefix)?;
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
        })
        .collect())
}

#[derive(serde::Deserialize)]
struct ManifestEntry {
    name: String,
    path: PathBuf,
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
    Ok(deduped
        .into_iter()
        .map(|e| Snapshot {
            name: e.name,
            platform: e.platform,
            path: e.path,
            threshold: e.threshold,
            engine: e.engine,
            format: e.format,
            content: None,
            ignore: e.ignore,
        })
        .collect())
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
    let (mut same_bytes, mut same_drawn, mut differ, mut unparsed) = (0, 0, Vec::new(), Vec::new());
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
    println!("PDFs in both runs: {}", same_bytes + same_drawn + differ.len());
    println!("  identical bytes:                   {same_bytes}");
    println!("  different bytes, same fingerprint: {same_drawn}");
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
    Ok(differ.is_empty())
}
