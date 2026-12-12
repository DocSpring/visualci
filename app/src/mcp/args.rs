//! The MCP tools' arguments, as their JSON schemas describe them to agents.

#![allow(clippy::doc_markdown)]

use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NoArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SkillArgs {
    /// A skill's name, such as `visualci-circleci`. Leave it out to list the skills.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OrgArgs {
    /// The organization's slug.
    pub org: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InviteArgs {
    /// The organization's slug.
    pub org: String,
    /// An email address, or a GitHub login (`octocat` or `@octocat`).
    pub invitee: String,
    /// `admin` (settings, projects, tokens, billing, members), `member` (send builds, review and approve) or `read`.
    pub role: InviteRole,
}

/// A member's role, lowest first.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InviteRole {
    /// Sees builds and snapshots; changes nothing.
    Read,
    /// Everything a build needs: uploads, review and approval.
    Member,
    /// Also settings, projects, tokens, billing and members.
    Admin,
}

impl From<InviteRole> for crate::auth::Role {
    fn from(r: InviteRole) -> Self {
        match r {
            InviteRole::Read => Self::Read,
            InviteRole::Member => Self::Member,
            InviteRole::Admin => Self::Admin,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateOrgArgs {
    /// Lowercase letters, digits and dashes; used in URLs.
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateProjectArgs {
    pub org: String,
    /// Lowercase letters, digits and dashes; used in URLs.
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
}

#[derive(Debug, JsonSchema)]
pub struct UpdateProjectArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    #[serde(flatten)]
    pub change: crate::domain::projects::SettingsChange,
}

/// Read through `serde_json::Value`, not with `#[serde(flatten)]`: flatten buffers the fields, and with serde_json's
/// `arbitrary_precision` on (the app's dependencies turn it on) a buffered number can't become an `f64` or `i32`, so
/// `threshold`, `dpi` and mask sizes were refused. The schema still describes the flattened shape.
impl<'de> Deserialize<'de> for UpdateProjectArgs {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut value = serde_json::Value::deserialize(d)?;
        let project = match value.as_object_mut().and_then(|m| m.remove("project")) {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(s)) => Some(s),
            Some(other) => return Err(D::Error::custom(format!("project is `org/project`, not {other}"))),
        };
        let change = serde_json::from_value(value).map_err(D::Error::custom)?;
        Ok(Self { project, change })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateTokenArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// What the token is for, e.g. `CircleCI`.
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteTokenArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The token's id, from `get_project`.
    pub token_id: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteProjectArgs {
    /// `org/project`: the project to delete.
    pub project: String,
    /// The project's full name, `org/project`, typed again to confirm.
    pub confirm: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListBuildsArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// Only builds of this branch.
    pub branch: Option<String>,
    /// How many, newest first (default 20, at most 100).
    pub limit: Option<u64>,
    /// Only builds whose changes wait for a review (a local build only for the person whose run it was).
    pub waiting_for_review: Option<bool>,
    /// Only builds in this state. `timed_out`: failed because nothing arrived for the project's
    /// `receive_timeout_minutes` (its CI job most likely stopped before finalizing); `failed` leaves those out.
    pub state: Option<ListState>,
}

/// A build's state, as `list_builds` filters by it.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ListState {
    /// Still being sent its snapshots.
    Receiving,
    /// Finalized, being compared.
    Processing,
    /// Compared: unchanged, changed or with failed snapshots.
    Completed,
    /// Failed as a whole (out of credits, an invalid visualci.yml, closed by its CI job), not counting timed out.
    Failed,
    /// Closed because nothing arrived for the project's `receive_timeout_minutes`: its CI job most likely stopped
    /// before `visualci build finalize`.
    TimedOut,
}

impl ListState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Receiving => "receiving",
            Self::Processing => "processing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BuildArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The build number (as in the build's URL) or its id.
    pub build: BuildRef,
    /// Also list unchanged snapshots (by default they're only counted).
    #[serde(default)]
    pub include_unchanged: bool,
    /// Skip this many listed snapshots (for the next page). Default 0.
    pub offset: Option<u32>,
    /// List at most this many snapshots, 1 to 200. Default 30. Longer lists also come grouped by state and name
    /// prefix, so a build with hundreds of new snapshots reads in one answer.
    pub limit: Option<u32>,
    /// Only snapshots in these states, comma-separated, from `changed`, `added`, `removed`, `failed`, `unchanged` and
    /// `ignored`. By default those that need attention (and unchanged ones with `include_unchanged`).
    pub states: Option<String>,
    /// Only these fields of each listed snapshot, comma-separated, such as `name,state,change,url`. By default every
    /// field that has a value: one that's null, false, 0 or empty is left out.
    pub fields: Option<String>,
    /// `change` (the default): changed snapshots with the largest change first, then added, removed, failed and the
    /// rest. `name`: by name.
    #[serde(default)]
    pub order: crate::domain::detail::ReviewOrder,
}

/// A build, by number (`12`, `"12"` or `"#12"`) or id: agents send either a number or a string.
#[derive(Debug, Clone)]
pub struct BuildRef(String);

impl<'de> Deserialize<'de> for BuildRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::String(s) => Ok(Self(s)),
            serde_json::Value::Number(n) => Ok(Self(n.to_string())),
            other => Err(serde::de::Error::custom(format!("build must be a number or a string, not {other}"))),
        }
    }
}

impl JsonSchema for BuildRef {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "BuildRef".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": ["integer", "string"] })
    }
}

impl std::ops::Deref for BuildRef {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for BuildRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SnapshotArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The build number or id.
    pub build: BuildRef,
    /// The snapshot's name, as `get_build` lists it, or its `id` from `get_build`.
    #[serde(default, deserialize_with = "crate::domain::snapshot_names::deserialize")]
    pub name: String,
    /// The snapshot's id, as `get_build` lists it: instead of `name` and `platform`.
    pub id: Option<String>,
    /// The snapshot's platform. Optional when the name is on one platform only.
    #[serde(default)]
    pub platform: String,
    /// Positions of the pages to include images for (from a previous answer), at most 6. Default: the first three
    /// changed pages.
    pub pages: Option<Vec<i32>>,
    /// Which images to include: `all` (base, head, diff; the default), `diff`, `head`, `base`, or `none`.
    /// For text, JSON and HTML: `head`, `base` or `all` adds that whole version's text.
    pub images: Option<String>,
    /// Scale images down to this width in pixels (default 1200). Large ones come back as JPEG; a very tall one is scaled
    /// to at most 24 million pixels (crop: changed to read it closely).
    pub max_width: Option<u32>,
    /// `changed` crops each image to the changed regions with a margin, for a close look at a small change on a tall
    /// page.
    pub crop: Option<String>,
    /// What the new side is compared with: `baseline` (the default, what review uses), `previous` (the newest earlier
    /// build of this snapshot on the branch: did a fix answer a comment there?), or an earlier build's number on the
    /// branch. Only `baseline` decides the review; the others are a view.
    pub against: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ContactSheetArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The build number or id.
    pub build: BuildRef,
    /// Which snapshots, by state: comma-separated, from `changed`, `added`, `removed`, `unchanged`, `ignored`
    /// (default `changed,added`).
    pub states: Option<String>,
    /// Skip this many (for the next sheet). Default 0.
    pub offset: Option<u32>,
    /// How many per sheet, at most 48. Default 24.
    pub limit: Option<u32>,
    /// Thumbnails per row, 1 to 8. Default 4.
    pub columns: Option<u32>,
    /// `sheet` (the default): the grid as one image. `links`: no image, and each snapshot gets week-long links to its
    /// first page's images (`head`, and `base` when changed or removed) with their sizes in bytes, to save and check.
    pub images: Option<String>,
    /// `change` (the default): the largest change first, then added and removed. `name`: by name.
    #[serde(default)]
    pub order: crate::domain::detail::ReviewOrder,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChangesetArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The pull request's number.
    pub pr: Option<i32>,
    /// A branch, instead of a pull request number.
    pub branch: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HistoryArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    #[serde(deserialize_with = "crate::domain::snapshot_names::deserialize")]
    pub name: String,
    #[serde(default)]
    pub platform: String,
    /// Only builds of this branch.
    pub branch: Option<String>,
    /// How many builds to look back (default 20, at most 200).
    pub limit: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RetryArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The build number or id.
    pub build: BuildRef,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The build number or id.
    pub build: BuildRef,
    /// `approve` or `reject`.
    pub action: String,
    /// Snapshot names to review; all changed snapshots when left out.
    #[serde(default, deserialize_with = "crate::domain::snapshot_names::deserialize_list")]
    pub snapshots: Option<Vec<String>>,
    /// Only the build's `added` (new) snapshots, only its `changed` ones, or only its `matching` ones (changes made
    /// only of changes merged pull requests approved: `get_build`'s `matches`), in one call. Not with `snapshots`.
    pub only: Option<String>,
    /// A change group's id from `get_build`'s `change_groups`: every snapshot with that same change, in one call.
    /// Not with `snapshots` or `only`.
    pub group: Option<String>,
    /// With `reject`: why (Markdown), so the next person or agent sees what's wrong. With `snapshots`, `only` or
    /// `group`, a comment thread on each rejected snapshot; otherwise one thread on the build. Approving is refused
    /// while a thread on the snapshot, or the build's, is open.
    pub comment: Option<String>,
    /// With `approve`: first resolve the branch's open build-level threads (a rejection's comment), once its note is
    /// answered. Threads on single snapshots still need resolve_comment.
    #[serde(default)]
    pub resolve: bool,
    /// Why you approved or rejected, in a sentence. It's shown wherever the review appears (the build's
    /// reviews, the pull request comment). A note, not a thread: it never blocks anything.
    pub note: Option<String>,
    /// Your own name (your session or tab), when several agents share one token: shown as "<agent> for <person>".
    pub agent: Option<String>,
    /// With `reject`: `flaky`, for a change that differs between runs, not in the code. Re-capture to clear it.
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListCommentsArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// A build: its branch's threads are listed (threads follow the branch).
    pub build: BuildRef,
    /// Only this snapshot's threads (its name, or its id from `get_build`).
    #[serde(default, deserialize_with = "crate::domain::snapshot_names::deserialize_opt")]
    pub snapshot: Option<String>,
    #[serde(default)]
    pub platform: String,
    /// Also resolved threads. Default: open ones only.
    #[serde(default)]
    pub include_resolved: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PostCommentArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The build being looked at.
    pub build: BuildRef,
    /// To reply: the thread's id. Leave out to start a thread.
    pub thread: Option<String>,
    /// To start a thread: the snapshot's name (or its id from `get_build`).
    #[serde(default, deserialize_with = "crate::domain::snapshot_names::deserialize_opt")]
    pub snapshot: Option<String>,
    #[serde(default)]
    pub platform: String,
    /// The page's position (from `get_snapshot`); leave out for the whole snapshot.
    pub page: Option<i32>,
    /// `head` (the new image, the default) or `base`.
    pub side: Option<String>,
    /// Where on the image: `{"kind": "image"}` (the default), `{"kind": "point", "x": 410, "y": 96}` or
    /// `{"kind": "box", "x": 120, "y": 80, "w": 300, "h": 140}`, in pixels of that side's image from its top left:
    /// the same units as `regions` in `get_snapshot`, so a region can be pinned as it is.
    pub anchor: Option<crate::domain::comments::Anchor>,
    /// Markdown.
    pub body: String,
    /// Your own name (your session or tab), when several agents share one token: shown as "<agent> for <person>".
    pub agent: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentIdArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The comment's id.
    pub comment: String,
    /// The new text (Markdown), for `update_comment`.
    pub body: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ResolveArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The thread's id.
    pub thread: String,
    /// `false` reopens it. Default `true`.
    pub resolved: Option<bool>,
    /// Your own name (your session or tab), when several agents share one token: shown as "<agent> for <person>".
    pub agent: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewPageArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    pub build: BuildRef,
    #[serde(deserialize_with = "crate::domain::snapshot_names::deserialize")]
    pub name: String,
    #[serde(default)]
    pub platform: String,
    /// The page's position, from `get_snapshot`.
    pub position: i32,
    /// `variant` (also accept this version: builds that render this page exactly like this also pass) or `ignore`
    /// (later builds that change exactly these areas of this snapshot, and nothing else, pass without review).
    pub action: String,
    /// Your own name (your session or tab), when several agents share one token: shown as "<agent> for <person>".
    pub agent: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateBuildArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The commit SHA the files come from.
    pub commit: String,
    pub branch: String,
    pub pr_number: Option<i32>,
    /// The branch the pull request merges into: the build compares with what it approved. Default: the project's
    /// default branch.
    pub base_branch: Option<String>,
    /// Ancestor commits, nearest first, for finding the baseline.
    #[serde(default)]
    pub parent_commits: Vec<String>,
    /// `ci` (the default) or `local` (a check from a laptop that never becomes a baseline).
    pub mode: Option<String>,
    /// Builds with different names (e.g. `pdfs`, `browser`) keep separate baselines. Default `default`.
    pub name: Option<String>,
    /// The build has only some of the project's snapshots; missing ones keep their last result and don't
    /// count as removed.
    #[serde(default)]
    pub subset: bool,
    /// Calls with the same nonce get the same build back (for parallel shards).
    pub nonce: Option<String>,
    /// Where the build runs: `ci` (the default), `local-mac`, `local-linux`. Screenshots keep a baseline set per
    /// environment; documents and text share one.
    pub environment: Option<String>,
    /// The repository's visualci.yml as JSON (the CLI sends it). Its fields override the project's settings for this
    /// build; ignore rules must each name their snapshots.
    pub config: Option<serde_json::Value>,
    /// How many shards will finalize the build (default 1).
    pub shard_total: Option<i32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UploadFile {
    /// The snapshot's name, unique in the build (e.g. the test's name).
    pub name: String,
    /// For screenshots: the browser or device, so each platform keeps its own baseline.
    #[serde(default)]
    pub platform: String,
    /// The file's bytes, base64. PDFs, PNG, JPEG or WebP images, or text (plain text, JSON, HTML, a serialized
    /// component tree).
    pub content_base64: String,
    /// The file's name or extension (e.g. `invoice.pdf`, `.png`, `response.json`), to tell images from text and JSON
    /// or HTML from plain text.
    pub filename: Option<String>,
    /// Text: `text`, `json` or `html`, overriding the file name. JSON is compared with keys sorted, HTML with
    /// attributes sorted and whitespace collapsed.
    pub format: Option<String>,
    /// The diff threshold (0 to 1), overriding the project's: 0 is exact, above 0 a perceptual colour threshold.
    pub threshold: Option<f64>,
    /// Documents: `pdfbox` or `mutool`, overriding the project's renderer.
    pub engine: Option<String>,
    /// Anything to keep with the snapshot (test file, URL, viewport).
    pub meta: Option<serde_json::Value>,
    /// Text: values to ignore in this snapshot only, `{json_paths, text_patterns}`, on top of the visualci.yml's or
    /// project's rules.
    pub ignore: Option<visualci_core::snapshot_text::IgnoreRules>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UploadArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    pub build: BuildRef,
    pub files: Vec<UploadFile>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FinalizeArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    pub build: BuildRef,
    /// The shard that finished, when the build has several.
    pub shard: Option<i32>,
    /// True when the build may have no snapshots on purpose. Otherwise a build that was sent none fails.
    pub allow_empty: Option<bool>,
    /// Why it has none, like "inputs unchanged" (the CI run skipped the tests): implies allow_empty, and shows in the
    /// build's summary with the build its baseline came from.
    pub empty_reason: Option<String>,
}

// Standard Support level 1 (standardsupport.dev): the schema names every field and its choices, with no field
// descriptions (so these structs have plain comments, not doc comments, which would become descriptions).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SendAction {
    Feedback,
}

#[derive(Debug, serde::Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackKind {
    Bug,
    Crash,
    WrongResult,
    Confusing,
    MissingFeature,
    Docs,
    Question,
    Other,
}

#[derive(Debug, serde::Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Impact {
    Blocked,
    WorkedAround,
    Friction,
}

#[derive(Debug, serde::Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    User,
    Agent,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SupportSendArgs {
    pub action: SendAction,
    pub title: Option<String>,
    pub kind: Option<FeedbackKind>,
    pub description: Option<String>,
    pub impact: Option<Impact>,
    pub task: Option<String>,
    pub request_ids: Option<Vec<String>>,
    pub tool: Option<String>,
    pub error: Option<String>,
    pub suggestion: Option<String>,
    pub source: Option<Source>,
    pub session: Option<String>,
    /// The agent sending it, as an object such as `{name, version, model}`.
    // An object schema, not a bare `true`: MCP clients built on the TypeScript SDK refuse the whole tool list when
    // a property's schema isn't an object.
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    pub agent: Option<serde_json::Value>,
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DownloadArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    pub build: BuildRef,
    /// Which snapshots: `changed` (the default), `added`, `removed`, `unchanged`, or `all`.
    pub state: Option<String>,
    /// Which images of each page: `base`, `head`, `diff`, `regions` (the head cropped to the changes). Default: base,
    /// head and diff.
    pub sides: Option<Vec<String>>,
    /// Only snapshots whose name matches this glob, like `v2/pdfjs/**`.
    pub glob: Option<String>,
    /// Seconds to wait for the archive (default 10, at most 20). Not ready by then: call again with the same arguments.
    pub wait: Option<u64>,
}
