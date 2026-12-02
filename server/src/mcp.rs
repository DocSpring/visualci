//! The MCP server at `/mcp` (Streamable HTTP, stateless), for coding agents. It can do everything the web app and
//! the CI API can, except buy credits (a person adds a card and decides what to spend): organizations, projects and
//! their settings, project tokens, builds (create, upload, finalize), the comparison of each snapshot page by page
//! (base, head and diff images, regions, text diffs), snapshot history, and reviews, down to single pages.
//!
//! Authenticated with `Authorization: Bearer ...`: a personal access token (`vcu_...`, everything its user can do in
//! every organization they belong to) or a project token (`vci_...`, that one project).

pub mod admin;
pub mod schema;

use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use base64::Engine;
use loco_rs::{
    bgworker::BackgroundWorker,
    prelude::{AppContext, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect},
};
use rmcp::{
    ErrorData, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock as Content, Implementation, ServerCapabilities, ServerConfig},
    service::{RequestContext, RoleServer},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::{
    blobstore::BlobStore,
    controllers::api::BuildResponse,
    models::{
        _entities::{credit_transactions, organizations as org_entity, snapshot_pages, users},
        blobs, builds, downloads, feedback, identities, invitations,
        memberships::Role,
        organizations, project_tokens, projects, snapshots, user_tokens,
    },
    settings::Settings,
    workers::process_build::{ProcessBuildWorker, ProcessBuildWorkerArgs},
};

const INSTRUCTIONS: &str = "VisualCI compares the PDFs, screenshots and images a test suite produces with approved \
baselines, page by page. After a CI run: `list_builds`, then `get_build` for the changed snapshots, then \
`get_snapshot` to look at a changed snapshot's pages (base, head and diff images, the changed regions, and the page's \
text diff). Fix the code when a change is a regression. Approve with `review` (or `review_page` for one page) only \
when the person you work for asked for the change. You can also run a comparison yourself (`create_build`, \
`upload_snapshots`, `finalize_build`), manage organizations, projects, settings and tokens, and read each organization's plan and usage. \
To set VisualCI up in a CI provider or test tool, or write visualci.yml, read the matching skill with `get_skill` first. Choosing a plan and paying are left to a person. Projects are named `org/project`; with a project token you can leave `project` out. \
`whoami` lists the newest builds waiting for a review (`list_builds` with `waiting_for_review` lists a project's): \
on a repository that pushes straight to main, review your push's build there. \
When something about VisualCI got in your way (a confusing error, a missing feature, a bug you worked around), send it \
with support_send, action feedback.";

/// At most this many pages' images go into one `get_snapshot` answer, unless pages are named.
const DEFAULT_IMAGE_PAGES: usize = 3;
/// At most this many bytes of files in one `upload_snapshots` call (after base64 decoding).
const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;

/// Who a request is from: a person (personal access token or OAuth), a project (project token), or staff on the admin
/// endpoint (`/mcp/admin`), who can read every organization.
#[derive(Clone, Debug)]
pub enum Principal {
    User(users::Model),
    Project(projects::Model),
    Staff(users::Model),
}

/// The name of the personal or project token a request came with, for "Approved by … with the token `CI`".
#[derive(Clone)]
pub struct TokenName(pub String);

#[derive(Clone)]
pub struct VisualCi {
    ctx: AppContext,
    tool_router: ToolRouter<Self>,
}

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
    pub role: Role,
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

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateProjectArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    #[serde(flatten)]
    pub change: projects::SettingsChange,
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
pub struct ListBuildsArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// Only builds of this branch.
    pub branch: Option<String>,
    /// How many, newest first (default 20, at most 100).
    pub limit: Option<u64>,
    /// Only builds whose changes wait for a review (a local build only for the person whose run it was).
    pub waiting_for_review: Option<bool>,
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
    /// `change` (the default): changed snapshots with the largest change first, then added, removed, failed and the
    /// rest. `name`: by name.
    #[serde(default)]
    pub order: snapshots::ReviewOrder,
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
    #[serde(default)]
    pub name: String,
    /// The snapshot's id, as `get_build` lists it: instead of `name` and `platform`.
    pub id: Option<String>,
    /// The snapshot's platform. Optional when the name is on one platform only.
    #[serde(default)]
    pub platform: String,
    /// Positions of the pages to include images for (from a previous answer). Default: the first three changed pages.
    pub pages: Option<Vec<i32>>,
    /// Which images to include: `all` (base, head, diff; the default), `diff`, `head`, `base`, or `none`.
    /// For text, JSON and HTML: `head`, `base` or `all` adds that whole version's text.
    pub images: Option<String>,
    /// Scale images down to this width in pixels (default 1200). Large ones come back as JPEG.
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
    /// `change` (the default): the largest change first, then added and removed. `name`: by name.
    #[serde(default)]
    pub order: snapshots::ReviewOrder,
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
    pub name: String,
    #[serde(default)]
    pub platform: String,
    /// Only builds of this branch.
    pub branch: Option<String>,
    /// How many builds to look back (default 20, at most 200).
    pub limit: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    pub build: BuildRef,
    /// `approve` or `reject`.
    pub action: String,
    /// Snapshot names to review; all changed snapshots when left out.
    pub snapshots: Option<Vec<String>>,
    /// Only the build's `added` (new) snapshots, only its `changed` ones, or only its `matching` ones (changes made
    /// only of changes merged pull requests approved: `get_build`'s `matches`), in one call. Not with `snapshots`.
    pub only: Option<String>,
    /// With `reject`: why, as a comment thread on each rejected snapshot (Markdown), so the next person or agent sees
    /// what's wrong. Approving a snapshot with an open thread is refused until the thread is resolved.
    pub comment: Option<String>,
    /// Why you approved or rejected, in a sentence. It's shown wherever the review appears (the build's
    /// reviews, the pull request comment). A note, not a thread: it never blocks anything.
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListCommentsArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// A build: its branch's threads are listed (threads follow the branch).
    pub build: BuildRef,
    /// Only this snapshot's threads (its name, or its id from `get_build`).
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
    pub anchor: Option<crate::models::comments::Anchor>,
    /// Markdown.
    pub body: String,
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
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewPageArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    pub build: BuildRef,
    pub name: String,
    #[serde(default)]
    pub platform: String,
    /// The page's position, from `get_snapshot`.
    pub position: i32,
    /// `variant` (both the old and the new page are fine: keep both as baselines) or `ignore` (ignore this exact
    /// change in later builds too).
    pub action: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateBuildArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The commit SHA the files come from.
    pub commit: String,
    pub branch: String,
    pub pr_number: Option<i32>,
    /// Ancestor commits, nearest first, for finding the baseline.
    #[serde(default)]
    pub parent_commits: Vec<String>,
    /// `ci` (the default) or `local` (a check from a laptop that never becomes a baseline).
    pub mode: Option<String>,
    /// Builds with different names (e.g. `pdfs`, `browser`) keep separate baselines. Default `default`.
    pub name: Option<String>,
    /// The build has only some of the project's snapshots; missing ones are carried forward, not removed.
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
    /// Seconds to wait for the archive (default 50, at most 60). Not ready by then: call again with the same arguments.
    pub wait: Option<u64>,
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

/// An enum's snake_case name, as the spec spells the choices.
fn choice<T: serde::Serialize>(v: Option<&T>) -> Option<String> {
    v.and_then(|v| serde_json::to_value(v).ok()).and_then(|v| v.as_str().map(str::to_string))
}

fn tool_error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![Content::text(message.into())])
}

fn internal(e: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(e.to_string(), None)
}

fn valid_slug(s: &str) -> bool {
    crate::models::organizations::valid_slug(s)
}

/// Who sent the request (`auth` put it in the HTTP request's extensions).
fn principal_of(rc: &RequestContext<RoleServer>) -> Option<Principal> {
    rc.extensions.get::<axum::http::request::Parts>().and_then(|p| p.extensions.get::<Principal>().cloned())
}

/// Kind, fingerprint and content type of an uploaded file, as the CLI works them out.
fn classify(filename: Option<&str>, bytes: &[u8]) -> Result<(&'static str, String, &'static str), String> {
    if bytes.starts_with(b"%PDF") {
        return Ok(("document", visualci_core::pdf::fingerprint_bytes(bytes).document, "application/pdf"));
    }
    let ext = filename.and_then(|f| f.rsplit('.').next()).unwrap_or("").to_ascii_lowercase();
    let image_type = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ if bytes.starts_with(b"\x89PNG") => Some("image/png"),
        _ if bytes.starts_with(b"\xff\xd8\xff") => Some("image/jpeg"),
        _ => None,
    };
    if let Some(content_type) = image_type {
        let fp = visualci_core::image_hash::fingerprint_bytes(bytes).map_err(|e| format!("decoding the image: {e}"))?;
        return Ok(("image", fp, content_type));
    }
    let format = visualci_core::snapshot_text::Format::detect(None, None, filename);
    Ok(("text", visualci_core::sha256_hex(bytes), format.content_type()))
}

impl VisualCi {
    pub fn new(ctx: AppContext) -> Self {
        let mut tool_router = Self::tool_router();
        schema::normalize_router(&mut tool_router);
        Self { ctx, tool_router }
    }

    fn settings(&self) -> Result<Settings, ErrorData> {
        Settings::from_context(&self.ctx).map_err(internal)
    }

    async fn org_slug(&self, project: &projects::Model) -> Result<String, ErrorData> {
        Ok(org_entity::Entity::find_by_id(project.organization_id)
            .one(&self.ctx.db)
            .await
            .map_err(internal)?
            .map(|o| o.slug)
            .unwrap_or_default())
    }

    /// An organization the caller may see, with the caller's role (`project` for a project token's own organization).
    async fn org(
        &self,
        rc: &RequestContext<RoleServer>,
        slug: &str,
    ) -> Result<Result<(organizations::Model, String), String>, ErrorData> {
        // The role as text: `admin`, `member` or `read`, or `project` for a project token, `staff` for staff.
        let Some(principal) = principal_of(rc) else { return Ok(Err("missing token".into())) };
        let not_found = || Err(format!("no organization {slug} that this token can see"));
        let Ok(org) = organizations::Model::find_by_slug(&self.ctx.db, slug).await else { return Ok(not_found()) };
        match principal {
            Principal::User(u) => match org.role_of(&self.ctx.db, u.id).await.map_err(internal)? {
                Some(role) => Ok(Ok((org, role.as_str().to_string()))),
                None => Ok(not_found()),
            },
            Principal::Project(p) if p.organization_id == org.id => Ok(Ok((org, "project".into()))),
            Principal::Project(_) => Ok(not_found()),
            Principal::Staff(_) => Ok(Ok((org, "staff".into()))),
        }
    }

    /// The caller's role in a project's organization: a person's membership; a project token acts for its own project
    /// as a member would (sends builds, reviews, comments), never as an admin (no tokens, settings or members: a CI
    /// secret that leaks must not mint itself new tokens or loosen the project's checks); staff (the admin endpoint)
    /// as an admin.
    async fn role_in(
        &self,
        rc: &RequestContext<RoleServer>,
        project: &projects::Model,
    ) -> Result<Option<Role>, ErrorData> {
        Ok(match principal_of(rc) {
            Some(Principal::User(u)) => {
                let org = org_entity::Entity::find_by_id(project.organization_id)
                    .one(&self.ctx.db)
                    .await
                    .map_err(internal)?;
                match org {
                    Some(org) => org.role_of(&self.ctx.db, u.id).await.map_err(internal)?,
                    None => None,
                }
            }
            Some(Principal::Project(p)) if p.id == project.id => Some(Role::Member),
            Some(Principal::Staff(_)) => Some(Role::Admin),
            _ => None,
        })
    }

    /// `Err(message)` unless the caller's role is at least `needed`.
    async fn need_role(
        &self,
        rc: &RequestContext<RoleServer>,
        project: &projects::Model,
        needed: Role,
        what: &str,
    ) -> Result<Result<(), String>, ErrorData> {
        let role = self.role_in(rc, project).await?;
        if role.is_some_and(|r| r >= needed) {
            return Ok(Ok(()));
        }
        let who = match needed {
            Role::Admin => "an admin",
            Role::Member => "a member (not read-only)",
            Role::Read => "a member",
        };
        Ok(Err(format!(
            "only {who} of the organization can {what}; you're {}",
            role.map_or("not a member", Role::as_str)
        )))
    }

    /// Why a project token can't approve in this project (its `tokens_can_approve` is off), else `None`.
    fn tokens_may_not_approve(&self, rc: &RequestContext<RoleServer>, project: &projects::Model) -> Option<String> {
        (matches!(principal_of(rc), Some(Principal::Project(_))) && !project.tokens_can_approve).then(|| {
            "this project keeps approving with people: a project token can't approve, accept a variant or ignore a \
             change (rejecting and commenting still work); a person approves in the web app, or with their own \
             token"
                .to_string()
        })
    }

    /// The project a tool works on: `org/project`, or the project token's own project.
    async fn project(
        &self,
        rc: &RequestContext<RoleServer>,
        arg: Option<&str>,
    ) -> Result<Result<projects::Model, String>, ErrorData> {
        let Some(principal) = principal_of(rc) else { return Ok(Err("missing token".into())) };
        let staff = matches!(principal, Principal::Staff(_));
        match principal {
            Principal::Project(p) => {
                if let Some(arg) = arg {
                    let own = format!("{}/{}", self.org_slug(&p).await?, p.slug);
                    if arg != own && arg != p.slug {
                        return Ok(Err(format!("this project token is for {own}, not {arg}")));
                    }
                }
                Ok(Ok(p))
            }
            Principal::User(u) | Principal::Staff(u) => {
                let Some(arg) = arg else {
                    return Ok(Err("name the project as `org/project` (list_organizations lists them)".into()));
                };
                let Some((org_slug, project_slug)) = arg.split_once('/') else {
                    return Ok(Err(format!("name the project as `org/project`, not {arg:?}")));
                };
                let not_found = || Err(format!("no project {arg} that you can see"));
                let Ok(org) = organizations::Model::find_by_slug(&self.ctx.db, org_slug).await else {
                    return Ok(not_found());
                };
                let Ok(p) = projects::Model::find_by_slugs(&self.ctx.db, org_slug, project_slug).await else {
                    return Ok(not_found());
                };
                // A public project (the demo) can be read by anyone; writes still need a role (`need_role`).
                if !staff && !p.public && org.role_of(&self.ctx.db, u.id).await.map_err(internal)?.is_none() {
                    return Ok(not_found());
                }
                Ok(Ok(p))
            }
        }
    }

    /// The OAuth app and agent a request came through, for recording on reviews.
    async fn via(&self, rc: &RequestContext<RoleServer>) -> builds::Via {
        let parts = rc.extensions.get::<axum::http::request::Parts>();
        let header = parts
            .and_then(|p| p.headers.get("x-agent"))
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().chars().take(100).collect::<String>())
            .filter(|v| !v.is_empty());
        let peer = rc.peer.peer_info().map(|i| {
            let c = &i.client_info;
            format!("{} {}", c.name, c.version).trim().chars().take(100).collect::<String>()
        });
        let client = match parts.and_then(|p| p.extensions.get::<crate::oauth::OAuthClient>()) {
            Some(c) => match crate::oauth::provider(&self.ctx) {
                Ok(provider) => {
                    use oauth_provider::Storage;
                    provider.storage().client(&c.client_id).await.ok().flatten().map(|c| c.name)
                }
                Err(_) => None,
            },
            None => None,
        };
        let token = parts.and_then(|p| p.extensions.get::<TokenName>()).map(|t| t.0.clone());
        let source = match (&client, principal_of(rc)) {
            (Some(_), _) => "oauth",
            (None, Some(Principal::Project(_))) => "project_token",
            _ => "personal_token",
        };
        builds::Via { source, client, agent: header.or(peer).filter(|a| !a.is_empty()), token }
    }

    /// Who's commenting: an agent (an MCP call), acting for its person or project token.
    async fn author(&self, rc: &RequestContext<RoleServer>) -> crate::models::comments::Author {
        let via = self.via(rc).await;
        crate::models::comments::Author {
            user_id: Self::user_id(rc),
            agent: Some(via.agent.or(via.client).unwrap_or_else(|| "an agent".to_string())),
        }
    }

    /// The build's snapshot named by name or id (with a platform when the name is on several).
    async fn snapshot_of(
        &self,
        build: &builds::Model,
        key: &str,
        platform: &str,
    ) -> Result<Result<snapshots::Model, String>, ErrorData> {
        Ok(self.find_snapshot(build, key, platform).await)
    }

    /// Each project's branches with open comment threads: `[{project, branch, open}]`.
    async fn open_threads(&self, projects: &[projects::Model]) -> Result<Vec<serde_json::Value>, ErrorData> {
        let mut out = Vec::new();
        for p in projects {
            let org = self.org_slug(p).await?;
            for (branch, open) in crate::models::comments::open_by_branch(&self.ctx.db, p.id).await.map_err(internal)? {
                out.push(json!({ "project": format!("{org}/{}", p.slug), "branch": branch, "open": open }));
            }
        }
        Ok(out)
    }

    fn user_id(rc: &RequestContext<RoleServer>) -> Option<i64> {
        match principal_of(rc) {
            Some(Principal::User(u) | Principal::Staff(u)) => Some(u.id),
            _ => None,
        }
    }

    async fn find_build(&self, project: &projects::Model, build: &str) -> Option<builds::Model> {
        let db = &self.ctx.db;
        if let Ok(number) = build.trim_start_matches('#').parse::<i32>() {
            return builds::Model::find_by_number(db, project.id, number).await.ok();
        }
        let pid = uuid::Uuid::parse_str(build).ok()?;
        builds::Model::find_by_pid(db, pid).await.ok().filter(|b| b.project_id == project.id)
    }

    /// The build's snapshot with this name: on the given platform, or on its only platform when none is given. The
    /// error says which platforms the name has when it's ambiguous or the platform is wrong.
    async fn find_snapshot(
        &self,
        build: &builds::Model,
        name: &str,
        platform: &str,
    ) -> Result<snapshots::Model, String> {
        // An id from `get_build` names one snapshot of the build.
        if let Ok(pid) = uuid::Uuid::parse_str(name) {
            return snapshots::Entity::find()
                .filter(snapshots::snapshots::Column::BuildId.eq(build.id))
                .filter(snapshots::snapshots::Column::Pid.eq(pid))
                .one(&self.ctx.db)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("no snapshot {name} in build {}", build.number));
        }
        let all = snapshots::Entity::find()
            .filter(snapshots::snapshots::Column::BuildId.eq(build.id))
            .filter(snapshots::snapshots::Column::Name.eq(name))
            .all(&self.ctx.db)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(s) = all.iter().find(|s| s.platform == platform) {
            return Ok(s.clone());
        }
        let platforms: Vec<&str> = all.iter().map(|s| s.platform.as_str()).collect();
        match (platform.is_empty(), platforms.as_slice()) {
            (_, []) => Err(format!("no snapshot {name:?} in build {}", build.number)),
            (true, [_]) => Ok(all[0].clone()),
            (true, many) => Err(format!(
                "{name:?} is in build {} on several platforms ({}): pass platform",
                build.number,
                many.join(", ")
            )),
            (false, found) => Err(format!(
                "{name:?} isn't in build {} on platform {platform:?}; it is on {}",
                build.number,
                found
                    .iter()
                    .map(|p| if p.is_empty() { "no platform".to_string() } else { format!("{p:?}") })
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }

    /// A build as the tools show it. `member` is false for someone outside the organization reading a public
    /// project, who doesn't see where a local build ran.
    async fn build_json(
        &self,
        project: &projects::Model,
        build: &builds::Model,
        member: bool,
    ) -> Result<serde_json::Value, ErrorData> {
        let settings = self.settings()?;
        let org = self.org_slug(project).await?;
        let response = BuildResponse::new(build, project, &org, &settings)
            .with_blocked(&self.ctx.db, build, project, &settings)
            .await
            .map_err(internal)?;
        let mut v = serde_json::to_value(response).map_err(internal)?;
        v["name"] = json!(build.name);
        v["branch"] = json!(build.branch);
        v["commit"] = json!(build.commit_sha);
        v["pr_number"] = json!(build.pr_number);
        v["mode"] = json!(build.mode);
        // Whether `review` can act on it now (it has finished comparing; review also waits up to a minute).
        v["reviewable"] = json!(build.reviewable());
        v["environment"] = json!(build.environment);
        v["environment_info"] = build.environment_info_for(member);
        v["created_at"] = json!(build.created_at.to_rfc3339());
        // Who reviewed it and how: a person in the web app, or an agent for its person, or a project token.
        v["reviews"] = json!(crate::models::reviews::shown(&self.ctx.db, build.id, 10).await.map_err(internal)?);
        // A large suite's groups (sc-8868): which matched their baselines and were carried forward unchanged.
        if let Some(groups) = crate::models::build_groups::summary(&self.ctx.db, build).await.map_err(internal)? {
            v["groups"] = groups;
        }
        Ok(v)
    }

    /// For someone whose projects have no builds yet: the public demo project and its newest build, to look at with
    /// `get_build` and `get_snapshot` before sending anything.
    async fn demo_if_new(&self, reachable: &[projects::Model]) -> Result<Option<serde_json::Value>, ErrorData> {
        let ids: Vec<i64> = reachable.iter().map(|p| p.id).collect();
        let any = builds::Entity::find()
            .filter(builds::builds::Column::ProjectId.is_in(ids))
            .one(&self.ctx.db)
            .await
            .map_err(internal)?
            .is_some();
        if any {
            return Ok(None);
        }
        let (org, slug) = (crate::tasks::demo_reset::ORG, crate::tasks::demo_reset::PROJECT);
        let Ok(demo) = projects::Model::find_by_slugs(&self.ctx.db, org, slug).await else { return Ok(None) };
        if !demo.public {
            return Ok(None);
        }
        let newest = builds::Model::recent(&self.ctx.db, demo.id, 20)
            .await
            .map_err(internal)?
            .into_iter()
            .find(|b| b.conclusion.as_deref() == Some("changes"));
        Ok(Some(json!({
            "project": format!("{org}/{slug}"),
            "build": newest.as_ref().map(|b| b.number),
            "url": format!("{}/{org}/{slug}", self.settings()?.app_url()),
            "note": "Your projects have no builds yet. This public demo shows what a review looks like: try get_build and get_snapshot on it (read-only).",
        })))
    }

    /// The newest builds of these projects whose changes wait for a review, at most 10: on a repository that pushes
    /// straight to the default branch, nothing else would remind the agent that pushed.
    /// A local build waits only for the person whose run it was (`user`; a project token sees none).
    async fn waiting_for_review(
        &self,
        reachable: &[projects::Model],
        user: Option<i64>,
    ) -> Result<Vec<serde_json::Value>, ErrorData> {
        let ids: Vec<i64> = reachable.iter().map(|p| p.id).collect();
        let pending: Vec<builds::Model> = builds::Entity::find()
            .filter(builds::builds::Column::ProjectId.is_in(ids))
            .filter(builds::builds::Column::ReviewState.eq("pending"))
            .order_by_desc(builds::builds::Column::Id)
            .limit(100)
            .all(&self.ctx.db)
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|b| b.waits_for(user))
            .take(10)
            .collect();
        let mut out = Vec::new();
        for b in pending {
            let Some(project) = reachable.iter().find(|p| p.id == b.project_id) else { continue };
            let org = self.org_slug(project).await?;
            let v = self.build_json(project, &b, false).await?;
            out.push(json!({
                "project": format!("{org}/{}", project.slug), "build": b.number, "branch": b.branch,
                "commit": b.commit_sha, "url": v["url"],
            }));
        }
        Ok(out)
    }

    async fn check_later(&self, build: &builds::Model) -> Result<(), ErrorData> {
        crate::workers::build_changed(&self.ctx, build.id).await.map_err(internal)?;
        Ok(())
    }
}

/// `let Some(x) = ... else return tool_error` for the `Result<Result<T, String>, ErrorData>` helpers.
macro_rules! need {
    ($e:expr) => {
        match $e.await? {
            Ok(v) => v,
            Err(message) => return Ok(tool_error(message)),
        }
    };
}

#[tool_router]
impl VisualCi {
    #[tool(
        description = "VisualCI's agent skills: setting VisualCI up in each CI provider and test tool, reviewing builds, local runs and visualci.yml. Without `name`, lists them; with it, returns that skill's SKILL.md.",
        annotations(title = "Get a skill", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn get_skill(&self, Parameters(args): Parameters<SkillArgs>) -> Result<CallToolResult, ErrorData> {
        let Some(name) = args.name else {
            let list: Vec<_> = crate::skills::all()
                .into_iter()
                .map(|s| json!({ "name": s.name, "description": s.description }))
                .collect();
            return Ok(CallToolResult::structured(json!({ "skills": list })));
        };
        match crate::skills::get(&name) {
            Some(skill) => Ok(CallToolResult::success(vec![Content::text(skill.text)])),
            None => Ok(tool_error(format!("no skill {name}; call get_skill without a name to list them"))),
        }
    }

    #[tool(
        description = "Who this token belongs to (a person or a project), the organizations and projects it can reach with each organization's setup checklist (`setup`: steps done and the next one), and the newest builds whose changes wait for a review (`waiting_for_review`, at most 10). With no builds yet, `demo` names the public demo project to look at first.",
        annotations(title = "Who am I", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn whoami(
        &self,
        Parameters(_): Parameters<NoArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        match principal_of(&rc) {
            Some(Principal::User(u)) => {
                let mut orgs = Vec::new();
                let mut reachable = Vec::new();
                for org in organizations::Model::for_user(&self.ctx.db, u.id).await.map_err(internal)? {
                    let role = org.role_of(&self.ctx.db, u.id).await.map_err(internal)?;
                    let projects: Vec<String> = projects::Model::for_organization(&self.ctx.db, org.id)
                        .await
                        .map_err(internal)?
                        .into_iter()
                        .map(|p| format!("{}/{}", org.slug, p.slug))
                        .collect();
                    let setup = crate::models::setup::state(&self.ctx.db, &org, Some(u.pid)).await.map_err(internal)?;
                    // Out of credits: why builds aren't compared, and what fixes it.
                    let blocked =
                        org.blocked(&self.ctx.db, self.settings()?.app_url(), None).await.map_err(internal)?;
                    orgs.push(json!({
                        "slug": org.slug, "name": org.name, "role": role, "projects": projects, "setup": setup,
                        "blocked": blocked,
                    }));
                    reachable.extend(projects::Model::for_organization(&self.ctx.db, org.id).await.map_err(internal)?);
                }
                let waiting = self.waiting_for_review(&reachable, Some(u.id)).await?;
                let ids = identities::for_users(&self.ctx.db, &[u.id])
                    .await
                    .map_err(internal)?
                    .remove(&u.id)
                    .unwrap_or_default();
                let mut out = json!({
                    "kind": "user", "name": u.name, "email": u.email, "identities": identities::json(&ids), "organizations": orgs,
                    "waiting_for_review": waiting,
                });
                let threads = self.open_threads(&reachable).await?;
                if !threads.is_empty() {
                    // Branches where someone asked something: an open thread blocks approving its snapshot.
                    out["open_comment_threads"] = json!(threads);
                }
                // Nothing sent yet: point at the public demo, so the first look is a real review.
                if let Some(demo) = self.demo_if_new(&reachable).await? {
                    out["demo"] = demo;
                }
                Ok(CallToolResult::structured(out))
            }
            Some(Principal::Project(p)) => {
                let org = self.org_slug(&p).await?;
                let waiting = self.waiting_for_review(std::slice::from_ref(&p), None).await?;
                let threads = self.open_threads(std::slice::from_ref(&p)).await?;
                let organization =
                    organizations::Model::find_by_id(&self.ctx.db, p.organization_id).await.map_err(internal)?;
                let blocked = organization
                    .blocked(&self.ctx.db, self.settings()?.app_url(), Some(organizations::Spender::of(&p)))
                    .await
                    .map_err(internal)?;
                Ok(CallToolResult::structured(json!({
                    "kind": "project", "project": format!("{org}/{}", p.slug), "waiting_for_review": waiting,
                    "open_comment_threads": threads, "blocked": blocked,
                })))
            }
            Some(Principal::Staff(u)) => {
                Ok(CallToolResult::structured(json!({ "kind": "staff", "name": u.name, "email": u.email })))
            }
            None => Ok(tool_error("missing token")),
        }
    }

    #[tool(
        description = "The organizations this token can reach, with each one's projects, the caller's role, and its plan and credits used this month.",
        annotations(
            title = "List organizations",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn list_organizations(
        &self,
        Parameters(_): Parameters<NoArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let orgs = match principal_of(&rc) {
            Some(Principal::User(u)) => organizations::Model::for_user(&self.ctx.db, u.id).await.map_err(internal)?,
            Some(Principal::Staff(_)) => organizations::Entity::find()
                .order_by_desc(organizations::organizations::Column::Id)
                .limit(200)
                .all(&self.ctx.db)
                .await
                .map_err(internal)?,
            Some(Principal::Project(p)) => organizations::Entity::find_by_id(p.organization_id)
                .one(&self.ctx.db)
                .await
                .map_err(internal)?
                .into_iter()
                .collect(),
            None => return Ok(tool_error("missing token")),
        };
        // A project token sees its own project, not the rest of the organization.
        let only = match principal_of(&rc) {
            Some(Principal::Project(p)) => Some(p.id),
            _ => None,
        };
        let mut list = Vec::new();
        for org in orgs {
            let projects: Vec<String> = projects::Model::for_organization(&self.ctx.db, org.id)
                .await
                .map_err(internal)?
                .into_iter()
                .filter(|p| only.is_none_or(|id| id == p.id))
                .map(|p| p.slug)
                .collect();
            let role = match Self::user_id(&rc) {
                Some(id) => org.role_of(&self.ctx.db, id).await.map_err(internal)?.map(|r| r.as_str().to_string()),
                None => Some("project".into()),
            };
            let usage = org.usage(&self.ctx.db).await.map_err(internal)?;
            list.push(
                json!({ "slug": org.slug, "name": org.name, "role": role, "usage": usage, "projects": projects }),
            );
        }
        Ok(CallToolResult::structured(json!({ "organizations": list })))
    }

    #[tool(
        description = "An organization: its members (role admin, member or read, and where each one's access came from: `github` when it follows their permission on the linked repositories, `invite`, `staff` or `created`), its projects (with each one's latest build), its plan, the credits used this month with what each thing costs (a snapshot check, a text diff, an image diff, a PDF page drawn) and its last 50 builds' usage. Choosing a plan and paying are left to a person in the web app.",
        annotations(
            title = "Get organization",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_organization(
        &self,
        Parameters(args): Parameters<OrgArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let (org, role) = need!(self.org(&rc, &args.org));
        // A project token sees its own project and the organization's plan and usage: not the members (their emails)
        // or the other projects.
        let only = match principal_of(&rc) {
            Some(Principal::Project(p)) => Some(p.id),
            _ => None,
        };
        let mut list = Vec::new();
        for p in projects::Model::for_organization(&self.ctx.db, org.id).await.map_err(internal)? {
            if only.is_some_and(|id| id != p.id) {
                continue;
            }
            let last = builds::Model::recent(&self.ctx.db, p.id, 1).await.map_err(internal)?;
            let last = match last.first() {
                Some(b) => Some(self.build_json(&p, b, true).await?),
                None => None,
            };
            list.push(json!({ "project": format!("{}/{}", org.slug, p.slug), "name": p.name, "last_build": last }));
        }
        let usage = org.usage(&self.ctx.db).await.map_err(internal)?;
        // The usage history names other projects' builds.
        let history: Vec<serde_json::Value> = if only.is_some() {
            Vec::new()
        } else {
            credit_transactions::Entity::find()
                .filter(credit_transactions::Column::OrganizationId.eq(org.id))
                .filter(credit_transactions::Column::Kind.is_in(["build", "render", "gallery"]))
                .order_by_desc(credit_transactions::Column::Id)
                .limit(50)
                .all(&self.ctx.db)
                .await
                .map_err(internal)?
                .into_iter()
                .map(|t| json!({ "credits": -t.amount, "kind": t.kind, "reference": t.reference, "created_at": t.created_at.to_rfc3339() }))
                .collect()
        };
        let url = format!("{}/{}/billing", self.settings()?.app_url(), org.slug);
        let user_pid = match principal_of(&rc) {
            Some(Principal::User(u)) => Some(u.pid),
            _ => None,
        };
        let setup = crate::models::setup::state(&self.ctx.db, &org, user_pid).await.map_err(internal)?;
        let members = if only.is_some() {
            Vec::new()
        } else {
            org.members_json(&self.ctx.db, role == "admin" || role == "staff").await.map_err(internal)?
        };
        let pending: Vec<serde_json::Value> = if role == "admin" || role == "staff" {
            invitations::Model::pending(&self.ctx.db, org.id)
                .await
                .map_err(internal)?
                .iter()
                .map(invitations::Model::json)
                .collect()
        } else {
            Vec::new()
        };
        Ok(CallToolResult::structured(json!({
            "slug": org.slug, "name": org.name, "role": role, "usage": usage, "members": members,
            "invitations": pending, "billing_url": url, "projects": list, "usage_history": history, "setup": setup,
        })))
    }

    #[tool(
        description = "Invite someone to an organization by email address or GitHub login (admins, with a personal access token). They're emailed, and join with `role` (admin, member or read) once they accept it in the web app, whether or not they already have an account. People with access to a linked repository on GitHub don't need an invitation: their access follows their permission there.",
        annotations(
            title = "Invite member",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn invite_member(
        &self,
        Parameters(args): Parameters<InviteArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let (org, role) = need!(self.org(&rc, &args.org));
        let Some(Principal::User(u) | Principal::Staff(u)) = principal_of(&rc) else {
            return Ok(tool_error("invitations need a personal access token"));
        };
        if !(role == "admin" || role == "staff") {
            return Ok(tool_error(format!("only an organization's admins can invite people; you're {role}")));
        }
        let invitee = match invitations::Invitee::parse(&args.invitee) {
            Ok(i) => i,
            Err(e) => return Ok(tool_error(e)),
        };
        if !u.staff {
            let address = invitee.address(&self.ctx.db).await.map_err(internal)?;
            if let Err(e) = invitations::may_send(&self.ctx.db, org.id, address.as_deref()).await.map_err(internal)? {
                return Ok(tool_error(e));
            }
        }
        let invitation =
            invitations::Model::invite(&self.ctx.db, org.id, &invitee, args.role, u.id).await.map_err(internal)?;
        let invitation = crate::access::for_invitee(&self.ctx.db, invitation, &invitee).await.map_err(internal)?;
        crate::notify::invited(&self.ctx, &org, &u, &invitation).await.map_err(internal)?;
        crate::notify::deliver_soon(&self.ctx);
        Ok(CallToolResult::structured(json!({
            "invitation": invitation.json(),
            "members": org.members_json(&self.ctx.db, true).await.map_err(internal)?,
        })))
    }

    #[tool(
        description = "Create an organization with you as its admin (personal access tokens only), on the Free plan.",
        annotations(
            title = "Create organization",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn create_organization(
        &self,
        Parameters(args): Parameters<CreateOrgArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(user_id) = Self::user_id(&rc) else {
            return Ok(tool_error("creating an organization needs a personal access token"));
        };
        if !valid_slug(&args.slug) {
            return Ok(tool_error(
                "slugs use lowercase letters, digits and dashes, and can't be a reserved word such as account or api",
            ));
        }
        let Some(user) = users::Entity::find_by_id(user_id).one(&self.ctx.db).await.map_err(internal)? else {
            return Ok(tool_error("missing user"));
        };
        if let Err(e) = organizations::may_create(&self.ctx.db, &user, &args.name).await.map_err(internal)? {
            return Ok(tool_error(e));
        }
        match organizations::Model::create_with_admin(&self.ctx.db, &args.slug, args.name.trim(), user_id).await {
            Ok(org) => {
                Ok(CallToolResult::structured(json!({ "slug": org.slug, "name": org.name, "plan": org.plan().name })))
            }
            Err(loco_rs::model::ModelError::EntityAlreadyExists) => {
                Ok(tool_error(format!("the slug {} is taken", args.slug)))
            }
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }

    #[tool(
        description = "Create a project in an organization (owners and admins). Then `create_project_token` for CI, and `update_project` to link its GitHub repository.",
        annotations(
            title = "Create project",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn create_project(
        &self,
        Parameters(args): Parameters<CreateProjectArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let (org, role) = need!(self.org(&rc, &args.org));
        if !(role == "admin" || role == "staff") {
            return Ok(tool_error("only an organization's admins can create projects (with a personal access token)"));
        }
        if !crate::models::projects::valid_slug(&args.slug) {
            return Ok(tool_error("project slugs use lowercase letters, digits and dashes, and can't be billing"));
        }
        match projects::Model::create(&self.ctx.db, org.id, &args.slug, args.name.trim()).await {
            Ok(p) => Ok(CallToolResult::structured(
                json!({ "project": format!("{}/{}", org.slug, p.slug), "settings": projects::Settings::from(&p) }),
            )),
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }

    #[tool(
        description = "A project's settings (renderer, dpi, threshold, CI mode, default branch, linked repository) and its tokens (names and prefixes; a token itself is shown only when it's created).",
        annotations(title = "Get project", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn get_project(
        &self,
        Parameters(args): Parameters<ProjectArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        let org = self.org_slug(&project).await?;
        // A public project's tokens are its members' business.
        let member = self.role_in(&rc, &project).await?.is_some();
        let tokens: Vec<serde_json::Value> = if !member {
            Vec::new()
        } else {
            project_tokens::Model::for_project(&self.ctx.db, project.id)
            .await
            .map_err(internal)?
            .into_iter()
            .map(|t| json!({ "id": t.id, "name": t.name, "prefix": t.token_prefix, "last_used_at": t.last_used_at.map(|d| d.to_rfc3339()), "created_at": t.created_at.to_rfc3339() }))
            .collect()
        };
        Ok(CallToolResult::structured(json!({
            "project": format!("{org}/{}", project.slug),
            "url": format!("{}/{org}/{}", self.settings()?.app_url(), project.slug),
            "settings": projects::Settings::from(&project),
            // The repository its CI builds come from, when the project isn't linked yet: link it with
            // `update_project` (`repository_url`).
            "repository_seen_in_ci": project.repository_seen_in_ci(&self.ctx.db).await.map_err(internal)?,
            // What's public: the gallery's manifest and each published screenshot's URL (visualci.yml's `gallery`).
            "gallery": crate::models::gallery::public_list(&self.ctx.db, self.settings()?.app_url(), &org, &project)
                .await
                .map_err(internal)?,
            "tokens": tokens,
        })))
    }

    #[tool(
        description = "Change a project's settings. Fields left out stay as they are. These are defaults: a build's visualci.yml overrides them field by field. `ignore_rules` replaces the project's rules for values in text snapshots that change on every run, as a list of `{snapshots, json_paths, text_patterns}`: `snapshots` is a required glob over snapshot names (`api/invoices/**`, `**` for all), `json_paths` like `$.generated_at`, `$.items[*].id`, `$..request_id`, and `text_patterns` regular expressions.",
        annotations(
            title = "Update project",
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn update_project(
        &self,
        Parameters(args): Parameters<UpdateProjectArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Admin, "change a project's settings").await? {
            return Ok(tool_error(e));
        }
        let mut change = args.change;
        if let Some(url) = change.repository_url.take()
            && Some(url.trim()) != project.repository_url.as_deref()
        {
            let user = match principal_of(&rc) {
                Some(Principal::User(u) | Principal::Staff(u)) => u,
                _ => {
                    return Ok(tool_error(
                        "linking a repository needs a person (signed in with the repository's forge, as an admin or \
                         maintainer of it), not a project token",
                    ));
                }
            };
            project = match crate::access::link_repository(
                &self.ctx,
                project,
                &user,
                &url,
                change.forge_token.as_deref(),
                change.move_link,
            )
            .await
            {
                Ok(p) => p,
                Err(loco_rs::Error::BadRequest(m)) => return Ok(tool_error(m)),
                Err(e) => return Err(internal(e)),
            };
        }
        if change.gallery_enabled == Some(false) && project.gallery_enabled {
            crate::workers::gallery_purge::purge_project_later(&self.ctx, &project).await.map_err(internal)?;
        }
        match project.change_settings(&self.ctx.db, change).await {
            Ok(p) => Ok(CallToolResult::structured(json!({ "settings": projects::Settings::from(&p) }))),
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }

    #[tool(
        description = "Create a project token (`vci_...`) for CI or the CLI. The token is in this answer only: store it where it's needed (e.g. as VISUALCI_TOKEN).",
        annotations(
            title = "Create project token",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn create_project_token(
        &self,
        Parameters(args): Parameters<CreateTokenArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Admin, "create project tokens").await? {
            return Ok(tool_error(e));
        }
        let name = args.name.trim();
        if name.is_empty() {
            return Ok(tool_error("give the token a name"));
        }
        let (row, token) = project_tokens::Model::generate(&self.ctx.db, project.id, name).await.map_err(internal)?;
        if let Some(user_id) = Self::user_id(&rc) {
            let kind =
                crate::notify::Kind::TokenCreated { name: name.to_string(), project: Some(project.slug.clone()) };
            crate::notify::security(&self.ctx.db, user_id, &kind, Some(project.organization_id))
                .await
                .map_err(internal)?;
            crate::notify::deliver_soon(&self.ctx);
        }
        Ok(CallToolResult::structured(json!({ "id": row.id, "name": row.name, "token": token })))
    }

    #[tool(
        description = "Delete a project token. Anything still using it (a CI variable) stops working.",
        annotations(
            title = "Delete project token",
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn delete_project_token(
        &self,
        Parameters(args): Parameters<DeleteTokenArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Admin, "delete project tokens").await? {
            return Ok(tool_error(e));
        }
        let deleted = project_tokens::Entity::delete_many()
            .filter(project_tokens::project_tokens::Column::Id.eq(args.token_id))
            .filter(project_tokens::project_tokens::Column::ProjectId.eq(project.id))
            .exec(&self.ctx.db)
            .await
            .map_err(internal)?;
        if deleted.rows_affected == 0 {
            return Ok(tool_error(format!("no token {} in this project", args.token_id)));
        }
        Ok(CallToolResult::structured(json!({ "deleted": args.token_id })))
    }

    #[tool(
        description = "List a project's builds, newest first: number, name, branch, commit, PR, state, conclusion (unchanged, changes or failed), review state, counts and URL. waiting_for_review: only builds whose changes wait for a review.",
        annotations(title = "List builds", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn list_builds(
        &self,
        Parameters(args): Parameters<ListBuildsArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        let member = self.role_in(&rc, &project).await?.is_some();
        let limit = args.limit.unwrap_or(20).clamp(1, 100);
        let mut list = Vec::new();
        for b in builds::Model::recent(&self.ctx.db, project.id, 1000).await.map_err(internal)? {
            if args.branch.as_ref().is_some_and(|br| *br != b.branch) {
                continue;
            }
            if args.waiting_for_review == Some(true) && !b.waits_for(Self::user_id(&rc)) {
                continue;
            }
            list.push(self.build_json(&project, &b, member).await?);
            if list.len() as u64 >= limit {
                break;
            }
        }
        Ok(CallToolResult::structured(json!({ "builds": list })))
    }

    #[tool(
        description = "A build's status and its snapshots that need attention, 30 at a time (offset and limit page through; longer lists also come grouped by state and name prefix) (changed, added, removed, failed), with how many pages changed in each, the largest change first (order: name to sort by name), and approved_elsewhere when the same new version was already approved on another branch (a hint: it approves nothing). Unchanged snapshots are only counted unless include_unchanged is set. `config` is the visualci.yml the build was sent (null when it had none: the project's settings applied). `flaky: true` marks a change whose content flipped back and forth over the branch's recent builds: often something that differs between runs (the time, an animation, a late font) rather than a real change, so check it before approving, and make the test deterministic. On a pull request's build, `on_main_unreviewed: true` marks a change that's the default branch's own unreviewed change (its newest build, still waiting for review, has it too), and `inherited` counts them: review those on main's build. `matches` marks a change made only of changes a merged pull request approved (two PRs that changed the same screen and merged separately): approve those with `review` and `only: \"matching\"`.",
        annotations(title = "Get build", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn get_build(
        &self,
        Parameters(args): Parameters<BuildArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let store = BlobStore::from_context(&self.ctx).map_err(internal)?;
        let org = self.org_slug(&project).await?;
        let build_url = format!("{}/{org}/{}/builds/{}", self.settings()?.app_url(), project.slug, build.number);
        let mut listed: Vec<snapshots::Model> = snapshots::Model::for_build(&self.ctx.db, build.id)
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|s| args.include_unchanged || s.is_change() || s.state == "failed")
            .collect();
        let sizes = snapshots::change_sizes(&self.ctx.db, build.id).await.map_err(internal)?;
        snapshots::sort_for_review(&mut listed, &sizes, args.order);
        let elsewhere = crate::models::baselines::approved_elsewhere(&self.ctx.db, build.id).await.map_err(internal)?;
        let matching = crate::models::matching::of_build(&self.ctx.db, build.id).await.map_err(internal)?;
        let inherited = crate::models::inherited::of_build(&self.ctx.db, &build, &project).await.map_err(internal)?;
        let project_url = format!("{}/{org}/{}", self.settings()?.app_url(), project.slug);
        let snapshot_url = |e: &crate::models::baselines::ApprovedElsewhere| {
            format!("{project_url}/builds/{}/snapshots/{}", e.build, e.snapshot_id)
        };
        // Long lists: a page of them (details only for those), with every listed snapshot grouped by state and the
        // start of its name ("added: screenshots/landing/ ×110").
        let total = listed.len();
        let offset = args.offset.unwrap_or(0) as usize;
        let limit = args.limit.unwrap_or(30).clamp(1, 200) as usize;
        let paged = total > limit || offset > 0;
        let mut groups: std::collections::BTreeMap<(String, String), usize> = std::collections::BTreeMap::new();
        if paged {
            for s in &listed {
                let prefix = s.name.rfind('/').map_or_else(String::new, |i| s.name[..=i].to_string());
                *groups.entry((s.state.clone(), prefix)).or_default() += 1;
            }
        }
        let flaky = snapshots::Model::flaky_in(&self.ctx.db, &build).await.map_err(internal)?;
        let mut items = Vec::new();
        for s in listed.into_iter().skip(offset).take(limit) {
            let attention = s.is_change() || s.state == "failed";
            let detail = if attention {
                Some(s.review_detail(&self.ctx.db, &store, snapshots::DEFAULT_CONTEXT).await.map_err(internal)?)
            } else {
                None
            };
            let pages = detail.as_ref().map(|d| &d.pages);
            let mut item = json!({
                "id": s.pid, "url": format!("{build_url}/snapshots/{}", s.pid),
                "name": s.name, "platform": s.platform, "kind": s.kind, "state": s.state, "review": s.review,
                "environment": s.environment, "matched_environment": s.matched_environment,
                "error": s.error,
                // How big the change is: the largest share of a page (or of the lines) that changed, and how many
                // pixels (or lines). The list puts the biggest first.
                "change": sizes.get(&s.id),
                // The same new version was already approved on another branch: a hint, it approves nothing here.
                "approved_elsewhere": elsewhere.get(&s.id).map(|e| {
                    let mut v = json!(e);
                    v["url"] = json!(snapshot_url(e));
                    v
                }),
                "pages": pages.map(Vec::len),
                "changed_pages": pages.map(|p| p.iter().filter(|p| p.state == "changed").count()),
                "moved_lines": detail.as_ref().map_or(0, |d| d.moved.len()),
            });
            if inherited.as_ref().is_some_and(|i| i.snapshot_ids.contains(&s.id)) {
                // Not this pull request's change: the base build on the default branch has it too, unreviewed.
                item["on_main_unreviewed"] = json!(true);
            }
            if let Some(m) = matching.get(&s.id) {
                // Every changed region is exactly a change a merged pull request approved: `review` with
                // `only: "matching"` approves these. A hint: it approves nothing by itself.
                item["matches"] = json!(m);
            }
            if s.is_change() && flaky.contains(&(s.name.clone(), s.platform.clone())) {
                // Its content flipped back and forth over the branch's recent builds: a hint, not a verdict.
                item["flaky"] = json!(true);
            }
            if let Some(format) = s.text_format() {
                item["format"] = json!(format.as_str());
                if let Some(text) = detail.as_ref().and_then(|d| d.text.as_ref()) {
                    let lines = pages.and_then(|p| p.first()).map(|p| &p.text_diff);
                    item["lines_added"] = json!(lines.map_or(0, |l| l.iter().filter(|l| l.tag == "+").count()));
                    item["lines_removed"] = json!(lines.map_or(0, |l| l.iter().filter(|l| l.tag == "-").count()));
                    if text.format == "json" {
                        item["json_changes"] = json!(text.json_changes.len());
                    }
                }
            }
            items.push(item);
        }
        let mut out = self.build_json(&project, &build, self.role_in(&rc, &project).await?.is_some()).await?;
        if let Some(base) = build.base_build_id {
            out["base_build"] = json!(builds::Model::find_by_id(&self.ctx.db, base).await.ok().map(|b| b.number));
        }
        // The visualci.yml the build was sent (null without one), and the CI mode it ran under.
        out["config"] = json!(build.config);
        // What changed, computed from the comparison ("invoice: page 1 changed (2 regions); 3 added").
        out["summary"] = json!(crate::summary::summary_line(&self.ctx.db, &build).await.map_err(internal)?);
        out["warnings"] = build.warnings.clone();
        out["ci_mode"] = json!(build.settings(&project).ci_mode());
        if paged {
            out["groups"] = json!(
                groups
                    .into_iter()
                    .map(|((state, prefix), count)| json!({ "state": state, "prefix": prefix, "count": count }))
                    .collect::<Vec<_>>()
            );
            out["listed"] = json!(format!("{} to {} of {total}", (offset + 1).min(total), (offset + limit).min(total)));
            out["next_offset"] = json!((offset + limit < total).then_some(offset + limit));
        }
        out["snapshots"] = json!(items);
        if let Some(i) = &inherited {
            // "3 changes are already on main and unreviewed (build #77)": they're main's, not this pull request's.
            out["inherited"] = i.json();
        }
        // Open comment threads on this build's branch: each blocks approving its snapshot until it's resolved.
        let threads = crate::models::comments::list(&self.ctx.db, project.id, &build.branch, None, false)
            .await
            .map_err(internal)?;
        if !threads.is_empty() {
            out["open_comment_threads"] = json!(threads);
        }
        Ok(CallToolResult::structured(out))
    }

    #[tool(
        description = "Many snapshots of a build at a glance: one image with a grid of thumbnails (each snapshot's first page, the new version, or the old one for a removed snapshot), and the list of what's in it in the same order, left to right and top to bottom, with each one's name, state and link. For checking a build with many added or changed snapshots in a few calls; page through with offset. Text snapshots have no thumbnail: look at them with get_snapshot.",
        annotations(title = "Contact sheet", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn contact_sheet(
        &self,
        Parameters(args): Parameters<ContactSheetArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let states: Vec<String> = args
            .states
            .as_deref()
            .unwrap_or("changed,added")
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let mut all: Vec<snapshots::Model> = snapshots::Model::for_build(&self.ctx.db, build.id)
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|s| s.kind != "text" && !s.is_config_item() && states.contains(&s.state))
            .collect();
        let sizes = snapshots::change_sizes(&self.ctx.db, build.id).await.map_err(internal)?;
        snapshots::sort_for_review(&mut all, &sizes, args.order);
        let offset = args.offset.unwrap_or(0) as usize;
        let limit = args.limit.unwrap_or(24).clamp(1, 48) as usize;
        let page: Vec<&snapshots::Model> = all.iter().skip(offset).take(limit).collect();
        let store = BlobStore::from_context(&self.ctx).map_err(internal)?;
        let org = self.org_slug(&project).await?;
        let build_url = format!("{}/{org}/{}/builds/{}", self.settings()?.app_url(), project.slug, build.number);
        let mut images = Vec::with_capacity(page.len());
        let mut list = Vec::with_capacity(page.len());
        for (i, s) in page.iter().enumerate() {
            let first = snapshot_pages::Entity::find()
                .filter(snapshot_pages::Column::SnapshotId.eq(s.id))
                .order_by_asc(snapshot_pages::Column::Position)
                .one(&self.ctx.db)
                .await
                .map_err(internal)?;
            let sha = first.and_then(|p| p.head_image.or(p.base_image));
            let bytes = match sha {
                Some(sha) => store.get(&sha).await.ok(),
                None => None,
            };
            images.push(bytes);
            list.push(json!({
                "n": offset + i + 1, "name": s.name, "platform": s.platform, "state": s.state, "review": s.review,
                "change": sizes.get(&s.id),
                "url": format!("{build_url}/snapshots/{}", s.pid),
            }));
        }
        let columns = args.columns.unwrap_or(4).clamp(1, 8);
        let header = json!({
            "build": build.number,
            "total": all.len(),
            "showing": format!("{} to {} of {}", if page.is_empty() { 0 } else { offset + 1 }, offset + page.len(), all.len()),
            "columns": columns,
            "next_offset": (offset + page.len() < all.len()).then_some(offset + page.len()),
            "snapshots": list,
        });
        let mut content = vec![Content::text(serde_json::to_string_pretty(&header).map_err(internal)?)];
        if !images.is_empty() {
            let (bytes, media_type) = crate::mcp_images::contact_sheet(&images, columns, 1200);
            content.push(Content::image(base64::engine::general_purpose::STANDARD.encode(bytes), media_type));
        }
        Ok(CallToolResult::success(content))
    }

    #[tool(
        description = "Look at one snapshot's comparison. Documents and images: for every page its operation (unchanged, changed, inserted, removed), the diff's changed pixels and regions, and the text diff; lines that moved to another page; and the base, head and diff images of changed pages (the first three, or the pages you name). Each page's `embed_url` has week-long links to its images, for a pull request comment or a report. Text, JSON and HTML snapshots: the format, the changes by JSON path (`items[3].price: 10 → 12`) and a unified diff of the normalized text (sorted JSON keys, one HTML node per line, ignore rules applied); `images: head`, `base` or `all` adds that whole version. An unchanged snapshot's images come too (its first pages), so any build's version can be looked at. Also the snapshot's open comment threads, each with the build it was drawn on. `against: \"previous\"` compares with the branch's previous build instead of the baseline, to check a fix against a comment left there.",
        annotations(title = "Get snapshot", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn get_snapshot(
        &self,
        Parameters(args): Parameters<SnapshotArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let key = args.id.as_deref().unwrap_or(&args.name);
        if key.is_empty() {
            return Ok(tool_error("pass the snapshot's name (or its id from get_build)"));
        }
        let snapshot = match self.find_snapshot(&build, key, &args.platform).await {
            Ok(s) => s,
            Err(e) => return Ok(tool_error(e)),
        };
        let store = BlobStore::from_context(&self.ctx).map_err(internal)?;
        let db = &self.ctx.db;
        let earlier = match args.against.as_deref().map(str::trim) {
            None | Some("" | "baseline") => None,
            Some(other) => {
                let number = match other {
                    "previous" => None,
                    n => match n.trim_start_matches('#').parse::<i32>() {
                        Ok(n) => Some(n),
                        Err(_) => return Ok(tool_error("against is baseline, previous, or an earlier build's number")),
                    },
                };
                match snapshot.earlier(db, &build, number).await.map_err(internal)? {
                    Some(found) => Some(found),
                    None => {
                        return Ok(tool_error(format!(
                            "{} has no {} on branch {} to compare with",
                            snapshot.name,
                            number.map_or("earlier build".to_string(), |n| format!("build #{n} before this one")),
                            build.branch
                        )));
                    }
                }
            }
        };
        let detail = match &earlier {
            Some((_, e)) => {
                let options = build.settings(&project).diff_options(&snapshot);
                snapshot.review_detail_against(db, &store, e, options, snapshots::DEFAULT_CONTEXT).await
            }
            None => snapshot.review_detail(db, &store, snapshots::DEFAULT_CONTEXT).await,
        }
        .map_err(internal)?;
        let compared_with = match &earlier {
            Some((b, _)) => json!({ "build": b.number, "note": "a view: review still compares with the baseline" }),
            None => json!("baseline"),
        };
        // Open threads on this snapshot of the branch, with the build each was drawn on.
        let open_threads = crate::models::comments::list(
            db,
            project.id,
            &build.branch,
            Some((&snapshot.name, &snapshot.platform)),
            false,
        )
        .await
        .map_err(internal)?;
        let org = self.org_slug(&project).await?;
        let url = format!(
            "{}/{org}/{}/builds/{}/snapshots/{}",
            self.settings()?.app_url(),
            project.slug,
            build.number,
            snapshot.pid
        );
        // Text, JSON and HTML: the unified diff and the JSON changes by path, with no images.
        if let Some(text) = &detail.text {
            let header = json!({
                "name": snapshot.name, "platform": snapshot.platform, "kind": snapshot.kind, "format": text.format,
                "state": snapshot.state, "review": snapshot.review, "error": snapshot.error, "build": build.number,
                "meta": snapshot.meta, "url": url, "note": text.note, "compared_with": compared_with,
                "open_comment_threads": open_threads,
                "base_lines": text.base_lines, "head_lines": text.head_lines,
                "json_changes": (text.format == "json").then(|| text.json_changes.iter().map(visualci_core::snapshot_text::PathChange::line).collect::<Vec<_>>()),
                "json_changes_truncated": text.json_changes_truncated,
                // The ignore rules applied to both sides, each with where it came from (file, test or project).
                "ignore_rules": build.settings(&project).applied_rules(&snapshot),
            });
            let mut content = vec![Content::text(serde_json::to_string_pretty(&header).map_err(internal)?)];
            let added = snapshot.state == "added";
            if !text.unified.is_empty() && !added {
                content.push(Content::text(text.unified.clone()));
            } else if added {
                let head = detail
                    .pages
                    .first()
                    .map(|p| p.text_diff.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"));
                content.push(Content::text(format!(
                    "New snapshot, no baseline. Its content:\n{}",
                    head.unwrap_or_default()
                )));
            }
            // Either version as it was, on request: `images: head`, `base` or `all` (any snapshot, unchanged too).
            let asked = args.images.as_deref();
            let side = |name: &str| asked == Some(name) || asked == Some("all");
            if side("head")
                && !added
                && let Some(head) = &text.head
            {
                content.push(Content::text(format!("This build's version:\n{head}")));
            }
            if side("base")
                && let Some(base) = &text.base
            {
                content.push(Content::text(format!("The baseline's version:\n{base}")));
            }
            return Ok(CallToolResult::success(content));
        }
        let (pages, moved) = (detail.pages, detail.moved);

        // Changed pages first; with none (an unchanged snapshot), the first pages, so any snapshot can be looked at.
        let wanted: Vec<i32> = match &args.pages {
            Some(p) => p.clone(),
            None => {
                let changed: Vec<i32> = pages
                    .iter()
                    .filter(|p| p.state == "changed")
                    .take(DEFAULT_IMAGE_PAGES)
                    .map(|p| p.position)
                    .collect();
                if changed.is_empty() {
                    pages.iter().take(DEFAULT_IMAGE_PAGES).map(|p| p.position).collect()
                } else {
                    changed
                }
            }
        };
        let which = args.images.as_deref().unwrap_or("all");
        let summary: Vec<serde_json::Value> = pages
            .iter()
            .map(|p| {
                json!({
                    "position": p.position,
                    "page": if snapshot.kind == "image" { None } else { p.head_index.or(p.base_index).map(|i| i + 1) },
                    "op": p.op, "state": p.state,
                    "changed_pixels": p.diff.as_ref().map(|d| d.changed_pixels),
                    "changed_fraction": p.diff.as_ref().map(|d| d.changed_fraction),
                    // A resized page or screenshot: the diff covers the larger canvas, both aligned top-left, and the
                    // extra rows or columns count as changed.
                    "size_changed": p.diff.as_ref().map(|d| d.size_changed),
                    "base_size": p.base_size,
                    "head_size": p.head_size,
                    "regions": p.diff.as_ref().map(|d| &d.regions),
                    "text_diff": p.text_diff.iter().map(|l| format!("{}{}", l.tag, l.text)).collect::<Vec<_>>(),
                    "images_included": wanted.contains(&p.position) && which != "none" && !p.expired,
                    "expired": p.expired,
                    // Week-long links to the page's images, for putting them in a pull request comment or a report.
                    "embed_url": (!p.expired).then(|| {
                        let url = |sha: &Option<String>| sha.as_ref().map(|s| store.embed_url(s));
                        json!({ "base": url(&p.base_image), "head": url(&p.head_image), "diff": url(&p.overlay_image) })
                    }),
                })
            })
            .collect();
        let header = json!({
            "name": snapshot.name, "platform": snapshot.platform, "kind": snapshot.kind, "state": snapshot.state,
            "review": snapshot.review, "error": snapshot.error, "build": build.number, "meta": snapshot.meta,
            "url": url,
            "compared_with": compared_with,
            "open_comment_threads": open_threads,
            "pages": summary,
            "moved_lines": moved.iter().map(|m| json!({ "text": m.text, "from_page": m.from_page + 1, "to_page": m.to_page + 1 })).collect::<Vec<_>>(),
        });

        let mut content = vec![Content::text(serde_json::to_string_pretty(&header).map_err(internal)?)];
        if which != "none" {
            let b64 = base64::engine::general_purpose::STANDARD;
            for p in pages.iter().filter(|p| wanted.contains(&p.position) && !p.expired) {
                // A screenshot or image is one picture: "page" is a PDF's word.
                let label = if snapshot.kind == "image" {
                    "image".to_string()
                } else {
                    p.head_index.or(p.base_index).map_or(String::new(), |i| format!("page {}", i + 1))
                };
                let images: Vec<(&str, &Option<String>)> = match which {
                    "diff" => vec![("diff", &p.overlay_image)],
                    "head" => vec![("head", &p.head_image)],
                    "base" => vec![("base", &p.base_image)],
                    _ => vec![("base", &p.base_image), ("head", &p.head_image), ("diff", &p.overlay_image)],
                };
                let regions = (args.crop.as_deref() == Some("changed"))
                    .then(|| p.diff.as_ref().map(|d| d.regions.clone()).filter(|r| !r.is_empty()))
                    .flatten();
                for (kind, sha) in images {
                    let Some(sha) = sha else { continue };
                    let bytes = store.get(sha).await.map_err(internal)?;
                    let (bytes, media_type) = crate::mcp_images::prepare(
                        &bytes,
                        regions.as_deref(),
                        args.max_width.unwrap_or(crate::mcp_images::DEFAULT_MAX_WIDTH).clamp(100, 4000),
                    );
                    let cropped = if regions.is_some() { ", cropped to the changes" } else { "" };
                    content.push(Content::text(format!("{label} ({}), {kind}{cropped}:", p.op)));
                    content.push(Content::image(b64.encode(bytes), media_type));
                }
            }
        }
        Ok(CallToolResult::success(content))
    }

    #[tool(
        description = "Everything a pull request (or branch) changes, across all of its builds, against the baseline it forked from: each suite's added, changed and removed snapshots, with where review stands for each (approved, here or in an earlier build of the PR; pending; rejected; failed). A per-build diff can hide a change approved in an earlier build; this doesn't. Use it as the final self-check before asking for a merge: nothing should be pending or unexpected.",
        annotations(
            title = "Get PR changeset",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_pr_changeset(
        &self,
        Parameters(args): Parameters<ChangesetArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        let target = match (args.pr, args.branch) {
            (Some(n), _) => crate::models::changeset::Target::Pr(n),
            (None, Some(b)) => crate::models::changeset::Target::Branch(b),
            (None, None) => return Ok(tool_error("name the pull request (`pr`) or a `branch`")),
        };
        let suites = crate::models::changeset::changeset(&self.ctx.db, &project, &target).await.map_err(internal)?;
        if suites.is_empty() {
            return Ok(tool_error("no CI builds for that pull request or branch in this project"));
        }
        Ok(CallToolResult::structured(crate::models::changeset::json(&suites)))
    }

    #[tool(
        description = "One snapshot across recent builds, newest first: in each build its state (unchanged, changed, added, removed, failed) and review. Use it to find when a page started changing.",
        annotations(
            title = "Snapshot history",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn snapshot_history(
        &self,
        Parameters(args): Parameters<HistoryArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        let limit = args.limit.unwrap_or(20).clamp(1, 200);
        let recent: Vec<builds::Model> = builds::Model::recent(&self.ctx.db, project.id, 2000)
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|b| args.branch.as_ref().is_none_or(|br| *br == b.branch))
            .take(usize::try_from(limit).unwrap_or(20))
            .collect();
        let ids: Vec<i64> = recent.iter().map(|b| b.id).collect();
        let found = snapshots::Entity::find()
            .filter(snapshots::snapshots::Column::BuildId.is_in(ids))
            .filter(snapshots::snapshots::Column::Name.eq(&args.name))
            .filter(snapshots::snapshots::Column::Platform.eq(&args.platform))
            .all(&self.ctx.db)
            .await
            .map_err(internal)?;
        let history: Vec<serde_json::Value> = recent
            .iter()
            .map(|b| {
                let s = found.iter().find(|s| s.build_id == b.id);
                json!({
                    "build": b.number, "branch": b.branch, "commit": b.commit_sha, "created_at": b.created_at.to_rfc3339(),
                    "state": s.map(|s| s.state.clone()), "review": s.and_then(|s| s.review.clone()),
                })
            })
            .collect();
        Ok(CallToolResult::structured(json!({ "name": args.name, "platform": args.platform, "history": history })))
    }

    #[tool(
        description = "Approve or reject a build's changes, some snapshots' changes (`snapshots`), or only its new or only its changed snapshots (`only`). Approved snapshots become the baseline, and the pull request's VisualCI check updates. Approve only changes the person you work for asked for. A build that's still comparing (straight after a run) is waited for, up to a minute.",
        annotations(title = "Review build", read_only_hint = false, destructive_hint = true, open_world_hint = false)
    )]
    async fn review(
        &self,
        Parameters(args): Parameters<ReviewArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Member, "review builds").await? {
            return Ok(tool_error(e));
        }
        if args.action == "approve"
            && let Some(refused) = self.tokens_may_not_approve(&rc, &project)
        {
            return Ok(tool_error(refused));
        }
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        // Straight after a run the build may still be comparing: wait for it rather than refusing.
        let build = match build.wait_until_reviewable(&self.ctx.db, std::time::Duration::from_secs(60)).await {
            Ok(b) => b,
            Err(e) => return Ok(tool_error(e.to_string())),
        };
        let ids = match (&args.snapshots, args.only.as_deref()) {
            (Some(_), Some(_)) => return Ok(tool_error("pass `snapshots` or `only`, not both")),
            (Some(names), None) => Some(
                snapshots::Model::for_build(&self.ctx.db, build.id)
                    .await
                    .map_err(internal)?
                    .into_iter()
                    .filter(|s| names.contains(&s.name))
                    .map(|s| s.id)
                    .collect(),
            ),
            (None, Some(only)) => match snapshots::Model::picked_by(&self.ctx.db, build.id, only).await {
                Ok(ids) => Some(ids),
                Err(e) => return Ok(tool_error(e.to_string())),
            },
            (None, None) => None,
        };
        if args.comment.is_some() && args.action != "reject" {
            return Ok(tool_error("a comment goes with `reject`; to comment otherwise, use post_comment"));
        }
        // A review with a project token is recorded without a user.
        let via = self.via(&rc).await;
        let rejected_ids = ids.clone();
        match build
            .clone()
            .review(&self.ctx.db, Self::user_id(&rc), &via, &args.action, ids, args.note.as_deref())
            .await
        {
            Ok(reviewed) => {
                if let Some(body) = &args.comment {
                    let author = self.author(&rc).await;
                    let place = crate::models::comments::Place {
                        page: None,
                        side: "head".into(),
                        anchor: crate::models::comments::Anchor::Image,
                    };
                    for s in snapshots::Model::for_build(&self.ctx.db, build.id).await.map_err(internal)? {
                        let named = rejected_ids.as_ref().is_none_or(|ids| ids.contains(&s.id));
                        if named && s.is_change() {
                            crate::models::comments::start(&self.ctx.db, &build, &s, &place, &author, body)
                                .await
                                .map_err(internal)?;
                        }
                    }
                }
                let build = reviewed;
                self.check_later(&build).await?;
                let superseded = build.supersede_older(&self.ctx.db).await.map_err(internal)?;
                for id in &superseded {
                    crate::workers::build_changed(&self.ctx, *id).await.map_err(internal)?;
                }
                let mut out = self.build_json(&project, &build, true).await?;
                if !superseded.is_empty() {
                    // The older pending builds this review covered.
                    out["superseded_builds"] = json!(superseded.len());
                }
                Ok(CallToolResult::structured(out))
            }
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }

    #[tool(
        description = "Comment threads on a build's branch: each with the build it was drawn on (`started_in_build`; its pin is on that build's image, and an open one still blocks approving the snapshot in newer builds), its snapshot, page, side (base or head), anchor (point, box or the whole image, in that image's pixels), whether it's resolved, and its comments with their authors (a person, or an agent and its name). Open threads only unless `include_resolved`. An open thread blocks approving its snapshot.",
        annotations(title = "List comments", read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn list_comments(
        &self,
        Parameters(args): Parameters<ListCommentsArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let snapshot = match &args.snapshot {
            Some(key) => match self.snapshot_of(&build, key, &args.platform).await? {
                Ok(s) => Some(s),
                Err(e) => return Ok(tool_error(e)),
            },
            None => None,
        };
        let threads = crate::models::comments::list(
            &self.ctx.db,
            project.id,
            &build.branch,
            snapshot.as_ref().map(|s| (s.name.as_str(), s.platform.as_str())),
            args.include_resolved,
        )
        .await
        .map_err(internal)?;
        Ok(CallToolResult::structured(json!({ "branch": build.branch, "threads": threads })))
    }

    #[tool(
        description = "Comment on a snapshot: start a thread pinned to a point or a box (in that image's pixels, like get_snapshot's regions) or the whole image of a page's head (new) or base (old) side, or reply in a thread (`thread`). Markdown. Use it to ask about a change you can't judge, or to say why you rejected one; a person's open thread on a snapshot stops `review` from approving it until someone resolves the thread. Replying reopens a resolved thread.",
        annotations(title = "Post comment", read_only_hint = false, destructive_hint = false, open_world_hint = false)
    )]
    async fn post_comment(
        &self,
        Parameters(args): Parameters<PostCommentArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        // Members only, as in the web app: an open thread blocks approving its snapshot, and its text reaches the
        // members' agents, so nobody outside (a public project's visitors) or read-only may start or reopen one.
        if let Err(e) = self.need_role(&rc, &project, Role::Member, "comment").await? {
            return Ok(tool_error(e));
        }
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let author = self.author(&rc).await;
        let db = &self.ctx.db;
        if let Some(thread) = &args.thread {
            let Ok(pid) = uuid::Uuid::parse_str(thread) else { return Ok(tool_error("thread is the thread's id")) };
            let Ok(t) = crate::models::comments::thread(db, project.id, pid).await else {
                return Ok(tool_error(format!("no thread {thread} in this project")));
            };
            return match crate::models::comments::reply(db, t, &author, &args.body).await {
                Ok(c) => Ok(CallToolResult::structured(json!({ "comment": c.pid, "thread": pid }))),
                Err(e) => Ok(tool_error(e.to_string())),
            };
        }
        let Some(key) = &args.snapshot else {
            return Ok(tool_error("name the snapshot to start a thread on, or the `thread` to reply in"));
        };
        let snapshot = match self.snapshot_of(&build, key, &args.platform).await? {
            Ok(s) => s,
            Err(e) => return Ok(tool_error(e)),
        };
        let place = crate::models::comments::Place {
            page: args.page,
            side: args.side.unwrap_or_else(|| "head".into()),
            anchor: args.anchor.unwrap_or(crate::models::comments::Anchor::Image),
        };
        match crate::models::comments::start(db, &build, &snapshot, &place, &author, &args.body).await {
            Ok(t) => Ok(CallToolResult::structured(
                json!({ "thread": t.pid, "snapshot": t.snapshot_name, "branch": t.branch }),
            )),
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }

    #[tool(
        description = "Edit one of your own comments (`body`, Markdown).",
        annotations(
            title = "Update comment",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn update_comment(
        &self,
        Parameters(args): Parameters<CommentIdArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Read, "change comments").await? {
            return Ok(tool_error(e));
        }
        let Some(body) = &args.body else { return Ok(tool_error("give the new `body`")) };
        let Ok(pid) = uuid::Uuid::parse_str(&args.comment) else {
            return Ok(tool_error("comment is the comment's id"));
        };
        let Ok((c, _)) = crate::models::comments::comment(&self.ctx.db, project.id, pid).await else {
            return Ok(tool_error(format!("no comment {} in this project", args.comment)));
        };
        let author = self.author(&rc).await;
        match crate::models::comments::edit(&self.ctx.db, c, &author, body).await {
            Ok(c) => Ok(CallToolResult::structured(json!({ "comment": c.pid, "body": c.body }))),
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }

    #[tool(
        description = "Resolve a comment thread once its question is answered (or reopen it with `resolved: false`). Resolving the open threads on a snapshot lets `review` approve it.",
        annotations(
            title = "Resolve comment",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn resolve_comment(
        &self,
        Parameters(args): Parameters<ResolveArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Member, "resolve comment threads").await? {
            return Ok(tool_error(e));
        }
        let Ok(pid) = uuid::Uuid::parse_str(&args.thread) else { return Ok(tool_error("thread is the thread's id")) };
        let Ok(t) = crate::models::comments::thread(&self.ctx.db, project.id, pid).await else {
            return Ok(tool_error(format!("no thread {} in this project", args.thread)));
        };
        let resolved = args.resolved.unwrap_or(true);
        let t =
            crate::models::comments::resolve(&self.ctx.db, t, resolved, Self::user_id(&rc)).await.map_err(internal)?;
        Ok(CallToolResult::structured(json!({ "thread": t.pid, "resolved": t.resolved_at.is_some() })))
    }

    #[tool(
        description = "Delete a comment (your own; an organization admin can delete anyone's). A thread left with no comments goes too.",
        annotations(
            title = "Delete comment",
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn delete_comment(
        &self,
        Parameters(args): Parameters<CommentIdArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Read, "change comments").await? {
            return Ok(tool_error(e));
        }
        let Ok(pid) = uuid::Uuid::parse_str(&args.comment) else {
            return Ok(tool_error("comment is the comment's id"));
        };
        let Ok((c, _)) = crate::models::comments::comment(&self.ctx.db, project.id, pid).await else {
            return Ok(tool_error(format!("no comment {} in this project", args.comment)));
        };
        let admin = self.role_in(&rc, &project).await?.is_some_and(Role::is_admin);
        let author = self.author(&rc).await;
        match crate::models::comments::delete(&self.ctx.db, c, &author, admin).await {
            Ok(thread_gone) => Ok(CallToolResult::structured(json!({ "deleted": pid, "thread_deleted": thread_gone }))),
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }

    #[tool(
        description = "Review one changed page: `variant` keeps the new page as another accepted baseline next to the old one (both are fine, e.g. a page that legitimately renders two ways); `ignore` ignores this exact change, in this build and later ones.",
        annotations(title = "Review page", read_only_hint = false, destructive_hint = true, open_world_hint = false)
    )]
    async fn review_page(
        &self,
        Parameters(args): Parameters<ReviewPageArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Member, "review builds").await? {
            return Ok(tool_error(e));
        }
        if let Some(refused) = self.tokens_may_not_approve(&rc, &project) {
            return Ok(tool_error(refused));
        }
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let snapshot = match self.find_snapshot(&build, &args.name, &args.platform).await {
            Ok(s) => s,
            Err(e) => return Ok(tool_error(e)),
        };
        match snapshot.page_action(&self.ctx.db, build, &project, args.position, &args.action, Self::user_id(&rc)).await
        {
            Ok(build) => {
                self.check_later(&build).await?;
                let superseded = build.supersede_older(&self.ctx.db).await.map_err(internal)?;
                for id in &superseded {
                    crate::workers::build_changed(&self.ctx, *id).await.map_err(internal)?;
                }
                let mut out = self.build_json(&project, &build, true).await?;
                if !superseded.is_empty() {
                    // The older pending builds this review covered.
                    out["superseded_builds"] = json!(superseded.len());
                }
                Ok(CallToolResult::structured(out))
            }
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }

    #[tool(
        description = "Start a build, as CI does: then `upload_snapshots` and `finalize_build`. VisualCI compares it with the baseline from the branch's ancestors (or the default branch).",
        annotations(title = "Create build", read_only_hint = false, destructive_hint = false, open_world_hint = false)
    )]
    async fn create_build(
        &self,
        Parameters(args): Parameters<CreateBuildArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Member, "send builds").await? {
            return Ok(tool_error(e));
        }
        let params = builds::CreateParams {
            commit: args.commit,
            branch: args.branch,
            pr_number: args.pr_number,
            parent_commits: args.parent_commits,
            mode: args.mode.unwrap_or_else(|| "ci".into()),
            name: args.name.unwrap_or_else(|| "default".into()),
            shard_total: args.shard_total.unwrap_or(1),
            subset: args.subset,
            nonce: args.nonce,
            config: args.config,
            environment: args.environment,
            environment_info: None,
        };
        crate::workers::expire_abandoned(&self.ctx, Some(project.id)).await.map_err(internal)?;
        match builds::Model::create(&self.ctx.db, &project, &params).await {
            Ok(build) => {
                if let Some(user) = Self::user_id(&rc) {
                    builds::Model::set_creator(&self.ctx.db, build.id, user).await.map_err(internal)?;
                }
                Ok(CallToolResult::structured(self.build_json(&project, &build, true).await?))
            }
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }

    #[tool(
        description = "Add files to a build that's still receiving: PDFs, PNG/JPEG/WebP images, or text snapshots (plain text, JSON, HTML, serialized component trees; `format` or the file name's extension decides), base64. Files VisualCI has seen before aren't stored again. Up to 64 MB per call; call it as often as needed.",
        annotations(
            title = "Upload snapshots",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn upload_snapshots(
        &self,
        Parameters(args): Parameters<UploadArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Member, "send builds").await? {
            return Ok(tool_error(e));
        }
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        if args.files.is_empty() || args.files.len() > 1000 {
            return Ok(tool_error("send 1 to 1000 files per call"));
        }
        let b64 = base64::engine::general_purpose::STANDARD;
        let mut decoded = Vec::with_capacity(args.files.len());
        let mut total = 0usize;
        for f in &args.files {
            let bytes = match b64.decode(f.content_base64.trim()) {
                Ok(b) => b,
                Err(e) => return Ok(tool_error(format!("{}: content_base64 isn't base64: {e}", f.name))),
            };
            total += bytes.len();
            if total > MAX_UPLOAD_BYTES {
                return Ok(tool_error("more than 64 MB of files in one call: split them over several calls"));
            }
            let (kind, fingerprint, content_type) = match classify(f.filename.as_deref(), &bytes) {
                Ok(c) => c,
                Err(e) => return Ok(tool_error(format!("{}: {e}", f.name))),
            };
            decoded.push((bytes, kind, fingerprint, content_type));
        }
        let params: Vec<snapshots::SnapshotParams> = args
            .files
            .iter()
            .zip(&decoded)
            .map(|(f, (bytes, kind, fingerprint, content_type))| snapshots::SnapshotParams {
                name: f.name.clone(),
                platform: f.platform.clone(),
                kind: (*kind).to_string(),
                fingerprint: fingerprint.clone(),
                sha256: visualci_core::sha256_hex(bytes),
                size: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
                content_type: (*content_type).to_string(),
                threshold: f.threshold,
                ignore_anti_aliasing: None,
                engine: f.engine.clone(),
                format: f.format.clone(),
                meta: f.meta.clone().unwrap_or(serde_json::Value::Null),
                ignore: f.ignore.clone(),
            })
            .collect();
        for p in &params {
            if let Err(e) = p.validate() {
                return Ok(tool_error(e));
            }
        }
        let settings = self.settings()?;
        let registrations =
            match build.register_snapshots(&self.ctx.db, &project, &settings.renderer_version, &params).await {
                Ok(r) => r,
                Err(e) => return Ok(tool_error(e.to_string())),
            };
        let store = BlobStore::from_context(&self.ctx).map_err(internal)?;
        let mut out = Vec::new();
        for (r, (bytes, _, _, content_type)) in registrations.into_iter().zip(decoded) {
            let stored = r.needs_upload;
            if stored {
                blobs::Model::store(&self.ctx.db, &store, bytes, content_type).await.map_err(internal)?;
            }
            out.push(json!({ "name": r.snapshot.name, "platform": r.snapshot.platform, "stored": stored }));
        }
        Ok(CallToolResult::structured(json!({ "build": build.number, "snapshots": out })))
    }

    #[tool(
        description = "Finish a build (or one shard of it): VisualCI renders and compares what was uploaded. Then poll `get_build` until its state is completed. A build that was sent no snapshots fails, unless allow_empty is true or empty_reason says why it has none (\"inputs unchanged\").",
        annotations(
            title = "Finalize build",
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn finalize_build(
        &self,
        Parameters(args): Parameters<FinalizeArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        if let Err(e) = self.need_role(&rc, &project, Role::Member, "send builds").await? {
            return Ok(tool_error(e));
        }
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let was_receiving = build.state == "receiving";
        let build = match args.empty_reason.as_deref() {
            Some(reason) => match build.allow_empty_because(&self.ctx.db, reason).await {
                Ok(b) => b,
                Err(e) => return Ok(tool_error(e.to_string())),
            },
            None => build,
        };
        let allow_empty = args.allow_empty.unwrap_or(false) || args.empty_reason.is_some();
        let build = match build.finalize_shard(&self.ctx.db, args.shard, allow_empty).await {
            Ok(b) => b,
            Err(e) => return Ok(tool_error(e.to_string())),
        };
        let build =
            if was_receiving { build.stop_if_out_of_credits(&self.ctx).await.map_err(internal)? } else { build };
        if was_receiving && build.state == "processing" {
            ProcessBuildWorker::perform_later(&self.ctx, ProcessBuildWorkerArgs { build_id: build.id })
                .await
                .map_err(internal)?;
        } else if was_receiving && build.state == "failed" {
            self.check_later(&build).await?;
        }
        Ok(CallToolResult::structured(self.build_json(&project, &build, true).await?))
    }

    #[tool(
        description = "Download a build's images as one tar.zst, for a close look at a big build or for checks of your own: a URL (it lasts an hour) and a summary, never the images themselves. Filter by `state` (changed by default, added, removed, unchanged, all), `sides` (base, head, diff, regions: the head cropped to the changes) and a `glob` on snapshot names. The archive has `<name>[@platform][/page-N]/{base,head,diff,regions}.png` and `manifest.json` (each snapshot's state, pages, changed fraction, regions and files). It's built in the background: when `state` is `building`, call again with the same arguments. Free.",
        annotations(
            title = "Download a build's images",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn download_build(
        &self,
        Parameters(args): Parameters<DownloadArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let project = need!(self.project(&rc, args.project.as_deref()));
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let filter = downloads::Filter { state: args.state, sides: args.sides, glob: args.glob };
        let (mut download, new) = match downloads::Model::request(&self.ctx.db, &build, &filter).await {
            Ok(d) => d,
            Err(e) => return Ok(tool_error(e.to_string())),
        };
        if new {
            crate::workers::build_download::BuildDownloadWorker::perform_later(
                &self.ctx,
                crate::workers::build_download::BuildDownloadWorkerArgs { download_id: download.id },
            )
            .await
            .map_err(internal)?;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(args.wait.unwrap_or(50).min(60));
        while matches!(download.state.as_str(), "pending" | "building") && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            download = downloads::Model::find_by_pid(&self.ctx.db, download.pid).await.map_err(internal)?;
        }
        let store = BlobStore::from_context(&self.ctx).map_err(internal)?;
        Ok(CallToolResult::structured(download.to_json(&store)))
    }

    #[tool(
        description = "Send something to the VisualCI team. Only about VisualCI itself. Never include secrets, credentials or the user's data. feedback: something got in your way and the work still got done (title, kind, description). Nobody replies. Send it without asking, once per problem, then tell the user what you sent. If a call fails, carry on and don't retry.",
        annotations(
            title = "Send to the VisualCI team",
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn support_send(
        &self,
        Parameters(args): Parameters<SupportSendArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let SendAction::Feedback = args.action;
        let Some(principal) = principal_of(&rc) else { return Ok(tool_error("missing token")) };
        let (user_id, project_id, account) = match &principal {
            Principal::User(u) | Principal::Staff(u) => (Some(u.id), None, format!("user:{}", u.id)),
            Principal::Project(p) => (None, Some(p.id), format!("project:{}", p.id)),
        };
        let client = rc
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|p| p.headers.get(axum::http::header::USER_AGENT))
            .and_then(|v| v.to_str().ok())
            .map(|s| s.chars().take(200).collect());
        let sender = feedback::Sender { user_id, project_id, account, channel: "mcp", client };
        let report = feedback::Report {
            title: args.title,
            kind: choice(args.kind.as_ref()),
            description: args.description,
            impact: choice(args.impact.as_ref()),
            task: args.task,
            request_ids: args.request_ids,
            tool: args.tool,
            error: args.error,
            suggestion: args.suggestion,
            category: None,
            source: choice(args.source.as_ref()),
            session: args.session,
            agent: args.agent,
            idempotency_key: args.idempotency_key,
        };
        match feedback::record(&self.ctx.db, sender, report).await {
            Ok((row, duplicate)) => {
                if !duplicate {
                    crate::workers::notify_feedback::notify_later(&self.ctx, row.id).await.map_err(internal)?;
                }
                let out = feedback::result(&row, duplicate);
                Ok(CallToolResult::structured(out))
            }
            Err(feedback::FeedbackError::Model(e)) => Err(internal(e)),
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for VisualCi {
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let tool = self.tool_router.get(&request.name).cloned();
        if let Some(refused) = tool.as_ref().and_then(|t| unknown_arguments(t, request.arguments.as_ref())) {
            return Ok(refused);
        }
        let mut request = request;
        if let Some(t) = &tool {
            coerce_numbers(t, request.arguments.as_mut());
        }
        let result =
            self.tool_router.call(rmcp::handler::server::tool::ToolCallContext::new(self, request, context)).await;
        explain_arguments(tool.as_ref(), result)
    }

    fn get_info(&self) -> ServerConfig {
        let mut capabilities = ServerCapabilities::builder().enable_tools().build();
        // Standard Support (standardsupport.dev): level 1, feedback only.
        let mut support = serde_json::Map::new();
        support.insert("level".into(), json!(1));
        capabilities.extensions = Some([("dev.standardsupport/support".to_string(), support)].into_iter().collect());
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("visualci", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// rmcp answers arguments it can't read with serde's message alone ("missing field `build`"). Add the tool's real
/// fields and an example call, so an agent can fix its call without listing the tools again.
pub(crate) fn explain_arguments(
    tool: Option<&rmcp::model::Tool>,
    result: Result<rmcp::model::CallToolResponse, rmcp::ErrorData>,
) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
    let (Some(tool), Ok(rmcp::model::CallToolResponse::Complete(mut r))) = (tool, result.clone()) else {
        return result;
    };
    let Some(message) = r.content.first().and_then(|c| c.as_text()).map(|t| t.text.clone()) else {
        return result;
    };
    if r.is_error != Some(true) || !message.starts_with("failed to deserialize parameters:") {
        return result;
    }
    r.content[0] = Content::text(format!("{message}\n\n{}", arguments_help(tool)));
    Ok(rmcp::model::CallToolResponse::Complete(r))
}

/// Arguments the tool doesn't take are refused, never ignored: a misspelled or made-up argument (a `comment` on a tool
/// that has none) would otherwise do nothing without a word, and the caller would believe it had. The refusal names
/// them and lists what the tool takes.
pub(crate) fn unknown_arguments(
    tool: &rmcp::model::Tool,
    arguments: Option<&serde_json::Map<String, serde_json::Value>>,
) -> Option<rmcp::model::CallToolResponse> {
    let empty = serde_json::Map::new();
    let properties = tool.input_schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    let mut unknown: Vec<&str> =
        arguments?.keys().map(String::as_str).filter(|k| !properties.contains_key(*k)).collect();
    if unknown.is_empty() {
        return None;
    }
    unknown.sort_unstable();
    let list = unknown.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
    let message = format!("{} doesn't take {list}.\n\n{}", tool.name, arguments_help(tool));
    Some(rmcp::model::CallToolResponse::Complete(CallToolResult::error(vec![Content::text(message)])))
}

/// Numbers sent as strings (`"500"` for an integer argument) are read as numbers: an agent whose copy of the tool's
/// schema is older, or that quotes everything, would otherwise get "expected u32" and have to try again. Only for
/// arguments whose schema says integer or number (and not also string), and only strings that are numbers; anything
/// else is left for the usual error naming the argument.
pub(crate) fn coerce_numbers(
    tool: &rmcp::model::Tool,
    arguments: Option<&mut serde_json::Map<String, serde_json::Value>>,
) {
    let Some(arguments) = arguments else { return };
    let empty = serde_json::Map::new();
    let properties = tool.input_schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    for (name, value) in arguments.iter_mut() {
        let Some(schema) = properties.get(name) else { continue };
        if let Some(kind) = numeric(schema) {
            if let Some(n) = value.as_str().and_then(|s| parse_number(s, kind)) {
                *value = n;
            }
        } else if schema_types(schema).contains(&"array")
            && let Some(kind) = schema.get("items").and_then(numeric)
            && let Some(items) = value.as_array_mut()
        {
            for item in items {
                if let Some(n) = item.as_str().and_then(|s| parse_number(s, kind)) {
                    *item = n;
                }
            }
        }
    }
}

fn schema_types(schema: &serde_json::Value) -> Vec<&str> {
    match schema.get("type") {
        Some(serde_json::Value::String(t)) => vec![t.as_str()],
        Some(serde_json::Value::Array(ts)) => ts.iter().filter_map(serde_json::Value::as_str).collect(),
        _ => vec![],
    }
}

/// `integer` or `number`, when that's what the argument is (an argument that also takes a string reads it itself).
fn numeric(schema: &serde_json::Value) -> Option<&'static str> {
    let types = schema_types(schema);
    if types.contains(&"string") {
        return None;
    }
    if types.contains(&"integer") {
        Some("integer")
    } else if types.contains(&"number") {
        Some("number")
    } else {
        None
    }
}

fn parse_number(s: &str, kind: &str) -> Option<serde_json::Value> {
    let s = s.trim();
    if kind == "integer" {
        s.parse::<i64>().ok().map(serde_json::Value::from)
    } else {
        s.parse::<f64>().ok().filter(|f| f.is_finite()).map(serde_json::Value::from)
    }
}

/// "get_snapshot takes: build (required; integer or string): The build number…" and an example call with the
/// required fields.
fn arguments_help(tool: &rmcp::model::Tool) -> String {
    let schema = &tool.input_schema;
    let required: Vec<&str> = schema
        .get("required")
        .and_then(|r| r.as_array())
        .map(|r| r.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let empty = serde_json::Map::new();
    let properties = schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    let mut lines = vec![format!("{} takes:", tool.name)];
    let mut example = serde_json::Map::new();
    let mut fields: Vec<(&String, &serde_json::Value)> = properties.iter().collect();
    fields.sort_by_key(|(name, _)| !required.contains(&name.as_str()));
    for (name, property) in fields {
        let kind = property_kind(property);
        let needed = required.contains(&name.as_str());
        let description = property
            .get("description")
            .and_then(|d| d.as_str())
            .map(|d| format!(": {}", d.split_whitespace().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        lines.push(format!("- {name} ({}{kind}){description}", if needed { "required; " } else { "" }));
        if needed {
            example.insert(name.clone(), example_value(name, &kind));
        }
    }
    if properties.is_empty() {
        lines.push("- no arguments".to_string());
    }
    lines.push(format!("Example: {}", serde_json::Value::Object(example)));
    lines.join("\n")
}

/// A property's JSON type in words: "string", "integer or string", "array", or "object" when the schema names a
/// definition.
fn property_kind(property: &serde_json::Value) -> String {
    let types: Vec<String> = match property.get("type") {
        Some(serde_json::Value::String(t)) => vec![t.clone()],
        Some(serde_json::Value::Array(ts)) => ts.iter().filter_map(|t| t.as_str()).map(str::to_string).collect(),
        _ => vec![],
    };
    let types: Vec<String> = types.into_iter().filter(|t| t != "null").collect();
    if types.is_empty() { "object".to_string() } else { types.join(" or ") }
}

fn example_value(name: &str, kind: &str) -> serde_json::Value {
    match kind.split(" or ").next().unwrap_or_default() {
        "integer" | "number" => json!(8),
        "boolean" => json!(true),
        "array" => json!([]),
        "string" => json!(format!("<{name}>")),
        _ => json!({}),
    }
}

/// The MCP endpoint as an axum service: stateless, so any web process can answer any request.
/// It answers only for our own hosts (DNS rebinding protection): the public URL's host, the hosts in
/// `settings.hosts`, and localhost for development.
pub fn service(ctx: &AppContext) -> StreamableHttpService<VisualCi, LocalSessionManager> {
    let hosts = allowed_hosts(ctx);
    let ctx = ctx.clone();
    StreamableHttpService::new(
        move || Ok(VisualCi::new(ctx.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_allowed_hosts(hosts),
    )
}

/// The hosts the MCP endpoints answer for (DNS rebinding protection).
fn allowed_hosts(ctx: &AppContext) -> Vec<String> {
    let mut hosts = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    let settings = Settings::from_context(ctx).ok();
    if let Some(host) = settings
        .as_ref()
        .and_then(|s| url::Url::parse(&s.public_url).ok())
        .and_then(|u| u.host_str().map(str::to_string))
    {
        hosts.push(host);
    }
    if let Some(named) = settings.as_ref().and_then(|s| s.hosts.as_ref()).and_then(crate::hosts::Hosts::new) {
        hosts.extend(named.names());
    }
    hosts.sort();
    hosts.dedup();
    hosts
}

/// Every MCP request needs a personal access token or a project token; who sent it goes into the request's extensions
/// for the tools.
pub async fn auth(State(ctx): State<AppContext>, mut request: Request, next: Next) -> Response {
    use oauth_provider::{Refusal, token::Kind};
    let header = request.headers().get(axum::http::header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    let token = oauth_provider::bearer(header).map(str::to_string);
    let (Ok(provider), Ok(settings)) = (crate::oauth::provider(&ctx), crate::settings::Settings::from_context(&ctx))
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let resource = crate::oauth::resource(&settings);
    let refusal = match token.as_deref() {
        None => Refusal::Missing,
        Some(t) if provider.config().prefixes.kind(t) != Kind::Other => match provider.verify(t, &resource).await {
            Ok(Ok(grant)) => match users::Model::find_by_pid(&ctx.db, &grant.subject).await {
                Ok(user) => {
                    request.extensions_mut().insert(crate::oauth::OAuthClient { client_id: grant.client_id });
                    request.extensions_mut().insert(Principal::User(user));
                    return next.run(request).await;
                }
                Err(_) => Refusal::Invalid("The token's user no longer exists.".into()),
            },
            Ok(Err(refusal)) => refusal,
            Err(e) => {
                tracing::error!(error = %e, "checking an OAuth access token");
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
        },
        Some(t) => {
            let principal = if t.starts_with(user_tokens::PREFIX) {
                user_tokens::Model::authenticate(&ctx.db, t).await.ok().map(|(u, name)| (Principal::User(u), name))
            } else {
                project_tokens::Model::authenticate(&ctx.db, t)
                    .await
                    .ok()
                    .map(|(p, name)| (Principal::Project(p), name))
            };
            match principal {
                Some((principal, name)) => {
                    request.extensions_mut().insert(principal);
                    request.extensions_mut().insert(TokenName(name));
                    return next.run(request).await;
                }
                None => Refusal::Invalid("The token is unknown or revoked.".into()),
            }
        }
    };
    // The challenge names the resource's metadata, which is how an MCP client finds the OAuth server.
    // Only `mcp`: the admin scope belongs to `/mcp/admin`, and a client that's told about it here would ask everyone
    // for it.
    let challenge = oauth_provider::provider::challenge(&resource, &["mcp".to_string()], &refusal);
    let message = match refusal {
        Refusal::Missing => {
            "Connect with OAuth (your MCP client opens VisualCI's sign-in), or send a personal (vcu_...) \
                             or project (vci_...) token as Authorization: Bearer <token>."
                .to_string()
        }
        Refusal::Invalid(why) => format!("{why} Connect again, or send a live token."),
        _ => "The token isn't accepted here.".to_string(),
    };
    (StatusCode::UNAUTHORIZED, [(axum::http::header::WWW_AUTHENTICATE, challenge)], message).into_response()
}
