//! A build's life from the command line: creating it, keeping it open while snapshots go up, running the test
//! command beside it and printing where it ended.

#[path = "fork_pr.rs"]
pub(crate) mod fork_pr;
#[path = "oidc.rs"]
pub(crate) mod oidc;

use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;

use crate::cli::{BuildOptions, Connection};
use crate::client::{self, Client, Snapshot};
use crate::config_file;
use crate::{BLOCKED, ci, stability};

/// While it lives, tells the server every few minutes that this command is still working on the build (sc-8896), so a
/// test suite that runs longer than the project's receive timeout before sending anything isn't closed as timed out.
/// Best effort: a failed call is tried again at the next tick. Stops when dropped.
pub(crate) struct KeepAlive {
    stop: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl KeepAlive {
    /// Every 5 minutes: well inside the shortest timeout (10 minutes).
    const EVERY: Duration = Duration::from_secs(300);

    pub(crate) fn start(client: &Client, build_id: &str) -> Self {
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
pub(crate) fn closing_on_error<T>(client: &Client, build_id: &str, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let result = work();
    // In a run of `--runs` the build isn't this process's: the `visualci test` that started the runs closes it
    if let Err(e) = &result
        && stability::capture_dir().is_none()
        && let Err(closing) = client.abort(build_id, &without_query_strings(&format!("{e:#}")))
    {
        eprintln!("visualci: couldn't close the build ({closing:#}); it times out on its own");
    }
    result
}

/// `message` with each URL's query string and fragment cut off: an error from an upload can name a presigned storage URL,
/// whose signature mustn't be kept on the build where the project's members read it.
pub(crate) fn without_query_strings(message: &str) -> String {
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
/// connection's options when given on the command line (and, for a run of `--runs`, the folder it captures into),
/// and return its exit status: its code, or 128 + the signal that ended it. While it runs this process
/// ignores Ctrl-C (the command, in the same process group, still gets it), so an interrupted run is still finalized.
pub(crate) fn run_tests(
    command: &[String],
    build_id: &str,
    mode: &str,
    connection: &Connection,
    capture: Option<&std::path::Path>,
) -> Result<i32> {
    let (program, args) = command.split_first().context("give the test command after --")?;
    let mut child = std::process::Command::new(program);
    child.args(args).env("VISUALCI_BUILD_ID", build_id).env("VISUALCI_MODE", mode);
    // A run of `--runs`: its snapshots go to its own folder, not the build (`stability`)
    if let Some(dir) = capture {
        child.env(stability::CAPTURE_ENV, dir);
        // `visualci stability` needs no token, but client libraries send nothing without one (the Ruby gem); nothing
        // is sent from a run anyway. `test --runs` has a real one, and the child keeps the person's sign-in.
        if build_id == "stability"
            && std::env::var_os("VISUALCI_TOKEN").is_none_or(|t| t.is_empty())
            && connection.token.is_none()
        {
            child.env("VISUALCI_TOKEN", "capture");
        }
    }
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
pub(crate) fn test_exit_code(status: i32, build: &client::Build, no_wait: bool) -> i32 {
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
pub(crate) struct IgnoreInterrupts {
    #[cfg(unix)]
    previous: [(libc::c_int, libc::sighandler_t); 2],
}

impl IgnoreInterrupts {
    pub(crate) fn new() -> Self {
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
pub(crate) const GROUP_MIN: usize = 500;

/// Send snapshots to a build and say what happened. A large suite (`GROUP_MIN`) asks first which groups of names
/// match their baselines, and sends only the others: the server carries the matched ones forward, charged per group.
pub(crate) fn send_snapshots(client: &Client, build_id: &str, snapshots: &[Snapshot]) -> Result<()> {
    let snapshots = &client::empty_as_failed(snapshots);
    let grouped = match std::env::var("VISUALCI_GROUPS").as_deref() {
        // A run of `--runs` keeps every snapshot, and asks the server nothing
        _ if stability::capture_dir().is_some() || stability::any_unstable() => false,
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

pub(crate) fn create_build(client: &Client, options: &BuildOptions) -> Result<client::Build> {
    create_build_from(client, options, client::git_context(options.environment.as_deref()))
}

/// Screenshots published from a folder outside git (and outside CI) have no commit or branch: they go to the
/// project's default branch, under a commit made from the files, so publishing the same files again is the same commit.
pub(crate) fn outside_git(context: &mut serde_json::Value, snapshots: &[Snapshot]) -> Result<()> {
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

/// The build's mode and the options from the command line, beside the git context in `params`.
pub(crate) fn with_options(params: &mut serde_json::Value, options: &BuildOptions, mode: String) {
    params["mode"] = json!(mode);
    params["name"] = json!(options.name);
    params["shard_total"] = json!(options.shards);
    params["subset"] = json!(options.subset);
    params["nonce"] = json!(options.nonce);
}

pub(crate) fn create_build_from(
    client: &Client,
    options: &BuildOptions,
    mut params: serde_json::Value,
) -> Result<client::Build> {
    let in_ci = client::running_in_ci();
    if options.mode.is_none() && !in_ci {
        eprintln!("visualci: local build (no CI detected; set VISUALCI_ENVIRONMENT=ci in CI)");
    }
    with_options(
        &mut params,
        options,
        options.mode.clone().unwrap_or_else(|| (if in_ci { "ci" } else { "local" }).into()),
    );
    // An invalid visualci.yml stops the build here, with the file's error, rather than running with other settings.
    let found = config_file::discover()?;
    if let Some(found) = &found {
        params["config"] = found.sent()?;
        if let Some(w) = found.newer_warning() {
            eprintln!("visualci: warning: {w}");
        }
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

/// The commit's own tag, when it has exactly one name: `git describe --exact-match --tags`.
pub(crate) fn git_tag() -> Option<String> {
    let out = std::process::Command::new("git").args(["describe", "--exact-match", "--tags", "HEAD"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|t| !t.is_empty())
}

/// The environment `publish` sends to when none is given: the gallery's in visualci.yml, else `ci`.
pub(crate) fn publish_environment(config: Option<&visualci_core::config::Config>) -> String {
    config
        .and_then(|c| c.gallery.as_ref())
        .map_or(visualci_core::config::GALLERY_ENVIRONMENT, visualci_core::config::Gallery::environment)
        .to_string()
}

pub(crate) fn print_build(client: &Client, build: &client::Build) -> Result<()> {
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

/// `visualci release`: record the commit as a version, named by the argument, else CI's tag, else the commit's own tag.
pub(crate) fn release(version: Option<String>, connection: Connection) -> Result<()> {
    let client = Client::from_env(connection.api_url, connection.token, connection.project)?;
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let version = version.or_else(|| ci::tag(&env)).or_else(git_tag).ok_or_else(|| {
        anyhow::anyhow!("name the version (visualci release v2.0.0): no CI tag, and the commit has no tag of its own")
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
    Ok(())
}

#[cfg(test)]
#[path = "builds_tests.rs"]
mod tests;
