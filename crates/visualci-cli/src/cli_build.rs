//! `visualci build`'s subcommands and their options.

use super::*;

#[derive(Args)]
pub(crate) struct BuildSnapshotArgs {
    /// The build's number or id.
    pub(crate) build: String,
    /// The snapshot's name, as `build show` lists it.
    pub(crate) name: String,
    /// The snapshot's platform, when the name is on more than one.
    #[arg(long, default_value = "")]
    pub(crate) platform: String,
    /// Pages to include images for (default: the first three changed pages).
    #[arg(long, value_delimiter = ',')]
    pub(crate) pages: Vec<i32>,
    /// Which images: `all` (base, head and diff; the default), `diff`, `head`, `base` or `none`.
    #[arg(long)]
    pub(crate) images: Option<String>,
    /// `changed` crops each image to the changed regions.
    #[arg(long)]
    pub(crate) crop: Option<String>,
    /// Scale images down to this width in pixels (default 1200).
    #[arg(long)]
    pub(crate) max_width: Option<u32>,
    /// Compare with `baseline` (the default), `previous` (the branch's previous build) or a build number.
    #[arg(long)]
    pub(crate) against: Option<String>,
    /// Save the images in this directory (created if needed), named by page and side.
    #[arg(long, value_name = "DIR")]
    pub(crate) save_images: Option<PathBuf>,
    /// Print the tool's whole result as JSON (images as base64).
    #[arg(long)]
    pub(crate) json: bool,
    #[command(flatten)]
    pub(crate) connection: Connection,
}

#[derive(Args)]
pub(crate) struct BuildDownloadArgs {
    /// The build's number or id.
    pub(crate) build: String,
    /// Which snapshots.
    #[arg(long, default_value = "changed", value_parser = ["changed", "added", "removed", "unchanged", "all"])]
    pub(crate) state: String,
    /// Which images of each page: base, head, diff and regions (the head cropped to its changes). Default: base,
    /// head and diff.
    #[arg(long, value_delimiter = ',', value_parser = ["base", "head", "diff", "regions"])]
    pub(crate) sides: Vec<String>,
    /// Only snapshots whose name matches this glob, like 'v2/pdfjs/**'.
    #[arg(long)]
    pub(crate) glob: Option<String>,
    /// The directory to unpack into (created if needed). Default: visualci-build-<build>.
    #[arg(long, value_name = "DIR")]
    pub(crate) out: Option<PathBuf>,
    /// Seconds to wait for the server to build the archive.
    #[arg(long, default_value_t = 600)]
    pub(crate) timeout: u64,
    /// Print the download as JSON (with the files written) instead of a summary.
    #[arg(long)]
    pub(crate) json: bool,
    #[command(flatten)]
    pub(crate) connection: Connection,
}

#[derive(Subcommand)]
pub(crate) enum BuildCommand {
    /// Create a build and print its id (export it as VISUALCI_BUILD_ID).
    Create {
        #[command(flatten)]
        options: BuildOptions,
        #[command(flatten)]
        connection: Connection,
        #[command(flatten)]
        fork: crate::builds::fork_pr::ForkArgs,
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
    /// Call any of the MCP server's tools, for an agent whose session doesn't list them yet.
    ///
    /// Call one of the MCP server's tools by name with its arguments as JSON (`visualci build tool contact_sheet
    /// '{"build": 12}'`), as an agent would over MCP. For a session that connected VisualCI's MCP server after it
    /// started, which lists none of its tools until it restarts.
    Tool {
        /// The tool's name, as in VisualCI's MCP server (`contact_sheet`, `review_page`, `whoami`...).
        name: String,
        /// The tool's arguments as one JSON object. Default `{}`.
        arguments: Option<String>,
        /// Print the tool's whole result as JSON.
        #[arg(long)]
        json: bool,
        /// With --json, save the result's images in this folder.
        #[arg(long)]
        save_images: Option<std::path::PathBuf>,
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
    Snapshot(BuildSnapshotArgs),
    /// Download a build's images as one archive and unpack it: `<name>/{base,head,diff}.png` (per page for documents)
    /// and a manifest.json listing each snapshot's state, changed fraction and regions. For a build with many changes,
    /// to look closely or run your own checks over the folder.
    Download(BuildDownloadArgs),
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
