//! The command line: its commands, subcommands and options (clap).

use std::path::PathBuf;

use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};

use crate::offline::{comment, init, mcp, render, report, review, verify};
use crate::{fetch, stability};

#[derive(Parser)]
#[command(name = "visualci", version, about = "Visual regression testing for documents, browsers and apps")]
pub(crate) struct Cli {
    /// Print how long each step takes.
    #[arg(long, global = true)]
    pub(crate) verbose: bool,
    #[command(subcommand)]
    pub(crate) command: Command,
}

/// The commands `visualci --help` lists, so it fits one 80x24 screen. `visualci help all` lists the others too.
const EVERYDAY: &[&str] = &["verify", "review", "fetch", "init", "report", "upload", "test", "check", "login"];

impl Cli {
    /// Parses the command line, with every command but [`EVERYDAY`]'s left out of `--help`. `visualci help all` prints
    /// them all, and exits.
    pub(crate) fn parse_args() -> Self {
        if std::env::args().skip(1).eq(["help", "all"]) {
            let _ = Self::command().print_help();
            std::process::exit(0);
        }
        let mut command = Self::command().after_help("Run `visualci help all` for every command.");
        let others: Vec<String> = command
            .get_subcommands()
            .map(|c| c.get_name().to_string())
            .filter(|name| !EVERYDAY.contains(&name.as_str()))
            .collect();
        for name in others {
            command = command.mut_subcommand(name, |c| c.hide(true));
        }
        Self::from_arg_matches(&command.get_matches()).unwrap_or_else(|e| e.exit())
    }
}

#[derive(Args, Clone)]
pub(crate) struct Connection {
    /// The server (default $VISUALCI_API_URL, else https://api.visualci.com).
    #[arg(long, global = true)]
    pub(crate) api_url: Option<String>,
    /// A project token (default $VISUALCI_TOKEN, else the token `visualci login` stored).
    #[arg(long, global = true)]
    pub(crate) token: Option<String>,
    /// `org/project`, for a personal token (default $VISUALCI_PROJECT, else visualci.yml's `project`).
    #[arg(long, global = true)]
    pub(crate) project: Option<String>,
}

#[derive(Args, Clone)]
pub(crate) struct BuildOptions {
    /// `ci` or `local`. Default: `ci` when the CLI detects a CI provider (or `CI=true`), else `local`. Local builds
    /// get no GitHub check; approving one sets the baselines for its branch and environment.
    #[arg(long)]
    pub(crate) mode: Option<String>,
    /// Several suites in one project each get their own build name.
    #[arg(long, default_value = "default")]
    pub(crate) name: String,
    /// Number of parallel shards that will finalize this build.
    #[arg(long, default_value_t = 1)]
    pub(crate) shards: i32,
    /// The build has only some of the project's snapshots: missing ones aren't "removed".
    #[arg(long)]
    pub(crate) subset: bool,
    /// Shards that each run `build create` with the same nonce (e.g. `$CIRCLE_WORKFLOW_ID-rspec`) share one build.
    #[arg(long)]
    pub(crate) nonce: Option<String>,
    /// Where the screenshots were taken, overriding the detected `ci`, `local-mac` or `local-linux` (and
    /// $VISUALCI_ENVIRONMENT). Screenshots keep a baseline set per environment.
    #[arg(long)]
    pub(crate) environment: Option<String>,
}

#[derive(Args, Clone)]
pub(crate) struct SnapshotOptions {
    /// The folder every snapshot name goes in (`screenshots` names `home.png` `screenshots/home`); a prefix that ends
    /// in `/`, `-`, `_` or `.` is kept as written (`v2-` names it `v2-home`).
    #[arg(long, default_value = "")]
    pub(crate) prefix: String,
    /// Keep each file's extension in its snapshot name (`welcome.html`), so files that differ only by their
    /// extension are different snapshots.
    #[arg(long)]
    pub(crate) keep_extension: bool,
    /// Platform tag, part of the baseline key (e.g. `ios-26.1/iphone-16`).
    #[arg(long, default_value = "")]
    pub(crate) platform: String,
    /// Diff threshold for these snapshots: 0 exact, else a perceptual colour threshold (0..1).
    #[arg(long)]
    pub(crate) threshold: Option<f64>,
    /// Render engine for PDFs: `pdfbox` or `mutool` (default: the project's).
    #[arg(long)]
    pub(crate) engine: Option<String>,
    /// How text files are compared: `text`, `json` (keys sorted) or `html` (attributes sorted, whitespace
    /// collapsed). Default: from each file's extension (`.json`, `.html`), else plain text.
    #[arg(long)]
    pub(crate) format: Option<String>,
    /// Read test frameworks' snapshot files and send one snapshot per test: `jest`, `vitest`, `insta`, `syrupy`,
    /// `rspec` (rspec-snapshot), or `auto` to detect each file's. Directories are searched for `.snap` and `.ambr`
    /// files; names are the file's path without `__snapshots__/` and the extension, then the test's name.
    #[arg(long, value_name = "FRAMEWORK")]
    pub(crate) from: Option<String>,
}

/// `visualci diff`'s arguments, in a struct of their own: clap builds each such struct in its own call, which keeps
/// `Command`'s builder small enough for Windows' 1 MB main-thread stack in a debug build (tests/stack.rs).
#[derive(Args)]
pub(crate) struct DiffArgs {
    pub(crate) base: PathBuf,
    pub(crate) head: PathBuf,
    /// 0 for exact; otherwise a perceptual colour threshold (0..1).
    #[arg(long, default_value_t = 0.0)]
    pub(crate) threshold: f64,
    /// Don't count anti-aliased pixels (perceptual mode).
    #[arg(long)]
    pub(crate) ignore_anti_aliasing: bool,
    /// Write an overlay image (changes in red) here.
    #[arg(long)]
    pub(crate) overlay: Option<PathBuf>,
}

#[derive(Args)]
pub(crate) struct TestArgs {
    /// The test command and its arguments, after `--`.
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true, value_name = "COMMAND")]
    pub(crate) command: Vec<String>,
    /// After the command, also send visualci.yml's `uploads` (for test runners that write snapshot files).
    #[arg(long)]
    pub(crate) upload: bool,
    /// Finalize and exit with the command's status, without waiting for the result.
    #[arg(long)]
    pub(crate) no_wait: bool,
    /// Seconds to wait for the result.
    #[arg(long, default_value_t = 900)]
    pub(crate) timeout: u64,
    /// Run the tests this many times (2 to 5) and list the snapshots that came out differently between runs; the
    /// last run is sent. It takes that many times as long.
    #[arg(long, value_parser = clap::value_parser!(u32).range(2..=i64::from(stability::MAX_RUNS)))]
    pub(crate) runs: Option<u32>,
    #[command(flatten)]
    pub(crate) options: BuildOptions,
    #[command(flatten)]
    pub(crate) snapshot: SnapshotOptions,
    #[command(flatten)]
    pub(crate) connection: Connection,
}

#[derive(Args)]
pub(crate) struct FailArgs {
    /// The snapshot's name, as the test would have sent it.
    pub(crate) name: String,
    /// What went wrong: the error and, ideally, where.
    #[arg(long, required_unless_present = "message_file", conflicts_with = "message_file")]
    pub(crate) message: Option<String>,
    /// Read the message from this file (a stack trace, the test's output).
    #[arg(long)]
    pub(crate) message_file: Option<PathBuf>,
    /// `document`, `image` or `text`. Default: from the name's extension, else a document.
    #[arg(long)]
    pub(crate) kind: Option<String>,
    #[arg(long, default_value = "")]
    pub(crate) platform: String,
    #[arg(long)]
    pub(crate) build: Option<String>,
    #[command(flatten)]
    pub(crate) connection: Connection,
}

#[derive(Args)]
pub(crate) struct CompareArgs {
    /// Snapshot names, as uploaded.
    pub(crate) names: Vec<String>,
    #[arg(long, default_value = "")]
    pub(crate) platform: String,
    #[arg(long)]
    pub(crate) build: Option<String>,
    #[arg(long)]
    pub(crate) wait: bool,
    /// Seconds to wait.
    #[arg(long, default_value_t = 120)]
    pub(crate) timeout: u64,
    /// Print every snapshot's result as JSON Lines instead.
    #[arg(long)]
    pub(crate) json: bool,
    #[command(flatten)]
    pub(crate) connection: Connection,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Print the fingerprint of each PDF or image as JSON.
    Fingerprint { files: Vec<PathBuf> },
    /// Compare two images on this machine.
    ///
    /// Compare two images locally and print the result as JSON. Exits 0 when they're the same, 1 when they differ,
    /// 2 on an error.
    Diff(DiffArgs),
    /// Check that two runs' PDFs have the same fingerprints.
    ///
    /// Check that PDF fingerprints are stable: compare same-named PDFs in two directories (two runs of the same
    /// tests). Exits 1 when any fingerprint differs.
    CompareRuns { first: PathBuf, second: PathBuf },
    /// Draw a PDF's pages as PNGs on this machine.
    ///
    /// Draw each page of a PDF as a PNG on this machine, with the engine VisualCI's renderer uses, to compare pages
    /// offline with `visualci diff`. Writes `<name>-page-<n>.png` into --out and prints the pages as JSON.
    Render(render::RenderArgs),
    /// Download a CI run's `visualci verify` results to review here.
    ///
    /// Download what `visualci verify` wrote in a CI run (its `visualci-results*` artifacts, from GitHub Actions or
    /// CircleCI) into the results folder (`.visualci`, or visualci.yml's `local.results`), to look at and approve here.
    /// Default: the newest run for this commit.
    Fetch(fetch::FetchArgs),
    /// Find your tests' screenshots and PDFs, and write visualci.yml.
    ///
    /// Find where your tests write screenshots and PDFs and their references, and write visualci.yml's
    /// `local.snapshots` for `visualci verify`. Changes nothing else.
    Init(init::InitArgs),
    /// Compare your tests' screenshots and PDFs with your references.
    ///
    /// Compare the screenshots and PDFs your tests wrote with the references your repository keeps, where
    /// visualci.yml's `local.snapshots` says, with no hosted service. Exits 0 when everything matches, 1 when
    /// something changed, is new or was removed, 2 on an error. `--update` makes the new files the references and
    /// stages them in git.
    Verify(verify::VerifyArgs),
    /// Look at verify's changes in your browser, and approve them.
    ///
    /// Compare as `verify` does, then open the results in your browser on 127.0.0.1: approving writes each new file
    /// over its reference and stages it in git. Exits 0 when nothing was rejected, 1 when something was, 2 on an
    /// error.
    Review(review::ReviewArgs),
    /// Write the pull request comment for verify's results.
    ///
    /// Write the pull request comment for `visualci verify`'s results, as VisualCI posts it, with its images: for
    /// Local VisualCI's GitHub Action, which posts it, or for another CI to post.
    Comment(comment::CommentArgs),
    /// Serve Local VisualCI's tools to a coding agent over MCP.
    ///
    /// An MCP server for coding agents on stdio: `--local` compares, shows and approves as `review` does.
    Mcp(mcp::McpArgs),
    /// Write verify's results as one HTML file anyone can open.
    ///
    /// Write the results folder's run as one HTML file (or a zip) anyone can open, read-only, with no server: for a CI
    /// artifact. Prints the path it wrote. Exits 0 when it wrote the report, 2 when it couldn't.
    Report(report::ReportArgs),
    /// Sign in from this machine.
    ///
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
    /// Add files or folders of them to a build.
    ///
    /// Add files (PDFs, images, text, JSON, HTML) or directories of them to a build. Snapshot names come from file
    /// paths. With `--from`, test frameworks' snapshot files (Jest, Vitest, insta, syrupy, rspec-snapshot) are split
    /// into one snapshot per test. With no paths and no manifest, sends the `uploads` listed in visualci.yml.
    Upload {
        paths: Vec<PathBuf>,
        /// A file listing snapshots, as a JSON array or JSON Lines: `{"name", "path", "platform"?, "threshold"?,
        /// "engine"?, "format"?, "ignore"?, "meta"?}`. Used by client libraries and test helpers, which choose names
        /// themselves. `ignore` (`{"json_paths": [...], "text_patterns": [...]}`) applies to that snapshot only; `meta`
        /// carries a derived snapshot's `derived_rects` (visualci.yml `derived`). A test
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
    /// Report that a test crashed before it wrote its snapshot.
    ///
    /// Report that a test crashed before it wrote a snapshot's file: the build shows the snapshot as failed under its
    /// own name, with this message beside the last approved version, instead of "removed". The build fails, as it does
    /// for a file that never arrived.
    ///
    ///   visualci fail invoices/acme --message "AttributeError: 'NoneType' object has no attribute 'total'"
    Fail(FailArgs),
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
    /// Compare some of a build's snapshots before it's finalized.
    ///
    /// Compare some snapshots of a build now, before it's finalized: a local run checks each test's snapshots as the
    /// test makes them. Prints each changed or new snapshot with its link and exits 1 when there's any; with --wait,
    /// asks again while PDFs render (exit 3 when it times out).
    Compare(CompareArgs),
    /// Run your tests inside one build, then print what changed.
    ///
    /// Run a test command inside one build: create the build, run the command with VISUALCI_BUILD_ID and
    /// VISUALCI_MODE (`local` or `ci`) set (so every
    /// test, process or worker that sends snapshots adds them to this build), then finalize it when the command ends,
    /// even when the tests fail or are interrupted (Ctrl-C), wait for the result and print what changed. A local run
    /// is a subset: what it didn't send isn't "removed". Exits with the command's status when it failed, else 0 when
    /// CI should pass, 1 when it shouldn't, 3 when the result didn't come in time and 4 when out of credits.
    ///
    ///   visualci test -- cargo test
    ///   visualci test --upload -- npx jest -u
    Test(TestArgs),
    /// Run your tests more than once and list what comes out different.
    ///
    /// Run a test command more than once and list the snapshots that come out differently between runs, sending
    /// nothing: images compared by their pixels, PDFs by what they draw, text after its ignore rules. With `--upload`,
    /// each run starts from an empty output folder. Exits 1 when any snapshot differs, else with the command's status.
    ///
    ///   visualci stability -- npx playwright test
    ///   visualci stability --runs 3 --upload -- npm test
    Stability {
        /// The test command and its arguments, after `--`.
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true, value_name = "COMMAND")]
        command: Vec<String>,
        /// How many runs, 2 to 5.
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u32).range(2..=i64::from(stability::MAX_RUNS)))]
        runs: u32,
        /// Also compare visualci.yml's `uploads` (for test runners that write snapshot files).
        #[arg(long)]
        upload: bool,
        #[command(flatten)]
        snapshot: SnapshotOptions,
        #[command(flatten)]
        connection: Connection,
    },
    /// Record a gallery version.
    ///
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
    /// Publish a full set of screenshots for a project's gallery.
    ///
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
    /// One-shot local check: upload, wait, and print what changed.
    ///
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
pub(crate) enum ConfigCommand {
    /// Check visualci.yml (the nearest one from here up, or the file given) and print what it sets. Exits 1 when it's
    /// invalid.
    Check {
        file: Option<PathBuf>,
        /// Also check these snapshot names (one a line, `-` for stdin) against the gallery: under `gallery.strict`,
        /// exit 1 when any the gallery publishes has no title in `gallery.entries`, as the build would fail.
        #[arg(long, value_name = "FILE")]
        names: Option<PathBuf>,
    },
    /// Print the JSON Schema for visualci.yml.
    Schema,
}

#[path = "cli_build.rs"]
mod build;
pub(crate) use build::{BuildCommand, BuildDownloadArgs, BuildSnapshotArgs};
