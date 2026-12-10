//! `visualci`: VisualCI's command-line client.

mod ancestors;
mod build_ids;
mod builds;
mod ci;
mod cli;
mod client;
mod compare;
mod config_file;
mod credentials;
mod http;
mod login;
mod manifest;
mod names;
mod offline;
mod stability;
mod tool_output;
mod uploads;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::Parser;
use serde_json::json;
use visualci_core::diff::{DiffOptions, diff};

use crate::builds::{
    KeepAlive, closing_on_error, create_build, create_build_from, outside_git, print_build, publish_environment,
    release, run_tests, send_snapshots, test_exit_code,
};
use crate::cli::{
    BuildCommand, BuildDownloadArgs, BuildOptions, BuildSnapshotArgs, Cli, Command, CompareArgs, ConfigCommand,
    DiffArgs, FailArgs, TestArgs,
};
use crate::client::{Client, Snapshot};
use crate::compare::{compare_runs, fingerprint, truncate_bytes};
use crate::login::login;
use crate::tool_output::{download_summary, print_tool_result, without_nulls};
use crate::uploads::{build_id, configured_uploads, describe_paths, snapshots_for, warn_unmatched_rules};

/// The exit status when a build can't be compared because its organization is out of credits.
pub(crate) const BLOCKED: i32 = 4;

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
        Command::Diff(DiffArgs { base, head, threshold, ignore_anti_aliasing, overlay }) => {
            let base = image::open(&base).with_context(|| format!("reading {}", base.display()))?.to_rgba8();
            let head = image::open(&head).with_context(|| format!("reading {}", head.display()))?.to_rgba8();
            let (result, overlay_image) = diff(&base, &head, DiffOptions { threshold, ignore_anti_aliasing });
            if let Some(path) = overlay {
                overlay_image.save(&path).with_context(|| format!("writing {}", path.display()))?;
            }
            println!("{}", serde_json::to_string_pretty(&result)?);
            // Exits 0 when the images are the same, 1 when they differ (as `diff` and `cmp` do), 2 on an error.
            if !result.is_identical() {
                std::process::exit(1);
            }
        }
        Command::Render(offline::render::RenderArgs { pdf, out, dpi, engine }) => {
            println!("{}", serde_json::to_string_pretty(&offline::render::render(&pdf, &out, dpi, &engine)?)?);
        }
        Command::Verify(args) => std::process::exit(offline::verify::run(&args)?),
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
            // A run of `--runs` (a client library's own finalize): the build is finalized after the last run
            if stability::capture_dir().is_some() {
                let _ = (build, shard, wait, timeout, allow_empty, empty_reason, connection);
                return Ok(());
            }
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
        Command::Build(BuildCommand::Snapshot(BuildSnapshotArgs {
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
        })) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let args = json!({
                "build": build, "name": name, "platform": platform,
                "pages": if pages.is_empty() { None } else { Some(pages) },
                "images": images, "crop": crop, "max_width": max_width, "against": against,
            });
            print_tool_result(&client.tool("get_snapshot", without_nulls(args))?, json, save_images.as_deref())?;
        }
        Command::Build(BuildCommand::Download(BuildDownloadArgs {
            build,
            state,
            sides,
            glob,
            out,
            timeout,
            json,
            connection,
        })) => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let filter = json!({
                "state": state,
                "sides": if sides.is_empty() { None } else { Some(sides) },
                "glob": glob,
            });
            // `#12` is a build number too, and a `#` in the URL would end its path (sc-9034's review).
            let build = build_ids::checked(Some(build.trim().trim_start_matches('#').to_string()))?;
            let download = client.download(&build, &without_nulls(filter), Duration::from_secs(timeout))?;
            let url = download["url"].as_str().context("the ready download has no URL")?;
            let dir = out.unwrap_or_else(|| PathBuf::from(format!("visualci-build-{build}")));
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
                snapshots.extend(manifest::read(&manifest)?);
            }
            names::normalize_names(&mut snapshots);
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
        // A run of `--runs` compares nothing as it goes: the runs are compared with each other at the end
        Command::Compare(_) if stability::capture_dir().is_some() => {}
        Command::Compare(CompareArgs { names, platform, build, wait, timeout, json, connection }) => {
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
        Command::Fail(FailArgs { name, message, message_file, kind, platform, build, connection }) => {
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
                meta: None,
                error: Some(message),
                kind,
            };
            client.add_snapshots(&build_id(build)?, std::slice::from_ref(&s))?;
            eprintln!("{} reported as failed", s.name);
        }
        Command::Snapshot { name, file, build, snapshot, connection } => {
            let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
            let s = Snapshot {
                name: format!("{}{name}", client::folder_prefix(&snapshot.prefix)),
                platform: snapshot.platform,
                path: file,
                threshold: snapshot.threshold,
                engine: snapshot.engine,
                format: snapshot.format,
                content: None,
                ignore: None,
                meta: None,
                error: None,
                kind: None,
            };
            let (_, uploaded) = client.add_snapshots(&build_id(build)?, &[s])?;
            eprintln!("1 snapshot, {uploaded} uploaded");
        }
        Command::Stability { command, runs, upload, snapshot, connection } => {
            let uploads = || configured_uploads(&snapshot);
            let uploads: Option<&dyn Fn() -> Result<Vec<Snapshot>>> = upload.then_some(&uploads);
            let run = |dir: &std::path::Path| run_tests(&command, "stability", "ci", &connection, Some(dir));
            let done = stability::run_all(runs, run, uploads)?;
            stability::report(runs, &done);
            std::process::exit(if done.unstable.is_empty() { done.status } else { 1 });
        }
        Command::Test(TestArgs { command, upload, no_wait, timeout, runs, mut options, snapshot, connection }) => {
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
                let mode = if local { "local" } else { "ci" };
                let status = {
                    let _alive = KeepAlive::start(&client, &build.id);
                    match runs {
                        None => run_tests(&command, &build.id, mode, &connection, None)?,
                        // Every run captured, compared, and the last one sent (sc-10697)
                        Some(runs) => {
                            let uploads = || configured_uploads(&snapshot);
                            let uploads: Option<&dyn Fn() -> Result<Vec<Snapshot>>> = upload.then_some(&uploads);
                            let run =
                                |dir: &std::path::Path| run_tests(&command, &build.id, mode, &connection, Some(dir));
                            let mut done = stability::run_all(runs, run, uploads)?;
                            stability::report(runs, &done);
                            names::normalize_names(&mut done.last);
                            stability::remember_unstable(&done.unstable);
                            client::check_unique(&done.last)?;
                            if !done.last.is_empty() {
                                send_snapshots(&client, &build.id, &done.last)?;
                            }
                            done.status
                        }
                    }
                };
                if upload && runs.is_none() {
                    let mut snapshots = configured_uploads(&snapshot)?;
                    names::normalize_names(&mut snapshots);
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
        Command::Release { version, connection } => release(version, connection)?,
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
            let mut snapshots = snapshots_for(&paths, &snapshot)?;
            names::normalize_names(&mut snapshots);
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
                let mut snapshots = snapshots_for(&paths, &snapshot)?;
                names::normalize_names(&mut snapshots);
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
