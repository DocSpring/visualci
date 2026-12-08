//! VisualCI's comment on a pull request (sc-8900, the forge side), ported from today's `workers::pr_comment`: one per
//! project and pull request, edited in place as its builds change. It gives each suite's newest build for the pull
//! request: counts, the review state, the changed screenshots and pages (at most [`MAX_IMAGES`]), what was removed,
//! and a link to the build. Each changed page shows what changed at a glance (sc-8784): the page with its changes
//! boxed and a before and after close-up of the largest change ([`super::comment_images`]), with the full before and
//! after images linked. Images are week-long signed URLs, since the forge shows them long after VisualCI could
//! refresh them.
//!
//! A pull request whose suites are all unchanged gets no comment (the passing check says so, and a comment would
//! only fill inboxes), unless the project's `comment_when_unchanged` is on. A comment already there is still
//! updated: GitHub doesn't email about edits. `BuildChanged` queues [`PostPrComment`], debounced per build. Deleting
//! the project queues it once per comment, which then says the project was deleted ([`render_deleted`]).

use std::collections::HashSet;

use laravel::db;
use laravel::queue::{Attempt, Queueable, job};
use sha2::Digest;

use super::ForgeKind;
use super::pr_comment_images::{PageImages, embed, images};
use super::report::{self, RateLimited, Refused};
use crate::domain::builds::{Stats, stats};
use crate::domain::changeset::{self, Target};
use crate::domain::credits::thousands;
use crate::domain::reviews::{self, Shown};
use crate::models::{Build, Organization, Project, SnapshotPage};
use crate::storage::BlobStore;

/// The comment's first line, so a person (or an agent) sees whose it is.
pub const MARKER: &str = "<!-- visualci:pr-comment -->";
/// At most this many changed snapshots get images; the rest are counted, with a link to the build.
pub const MAX_IMAGES: usize = 4;
/// What an unstable snapshot is, under the table when one is shown.
pub const UNSTABLE: &str = "Unstable: it came out differently between runs of the same commit, so the change may not \
                            be the code's. Check it before approving.";
/// At most this many removed snapshots are named.
pub const MAX_REMOVED: usize = 20;

/// One changed snapshot: its page with the changes boxed, a before and after close-up of the largest change, and
/// links to the full before and after images, when it has them.
#[derive(Debug, Clone, Default)]
pub struct Change {
    pub name: String,
    pub state: String,
    /// `document`, `image` or `text`: a text snapshot has no images to show.
    pub kind: String,
    pub before: Option<String>,
    pub after: Option<String>,
    /// The changed page's diff overlay with each group of changes boxed ([`comment_images`]).
    pub boxed: Option<String>,
    /// The largest change, before and after, enlarged.
    pub closeup: Option<(String, String)>,
    /// Content moved down or up the page: only the band where it starts is boxed, and the row says so.
    pub moved: bool,
    /// The whole image changed: `boxed` is its before and after side by side, and the row says so.
    pub whole: bool,
    /// The page is too tall to show whole: the rows its boxed image shows, first and past the last, of how many it
    /// has. The row says so.
    pub rows: Option<[u32; 3]>,
    /// How many areas of the shown page an ignore rule masked: left out of its diff, and named in the row, since the
    /// images are shown as they are.
    pub masked: usize,
    /// The shown page draws the same pixels with other text (an invisible OCR layer redone): the row says so, since its
    /// images show no change.
    pub text_only: bool,
    /// It came out differently between runs of the same commit (`snapshots.unstable`): the change may not be the code's.
    pub unstable: bool,
}

/// One suite's newest build for the pull request.
#[derive(Debug, Clone, Default)]
pub struct Suite {
    pub project: String,
    pub name: String,
    pub number: i32,
    pub url: String,
    pub state: String,
    pub review_state: String,
    pub stats: Stats,
    pub error: Option<String>,
    pub changes: Vec<Change>,
    pub more_changes: usize,
    /// How many of those not shown are unstable, so the row counting them says so.
    pub more_unstable: usize,
    pub removed: Vec<String>,
    pub more_removed: usize,
    /// "This PR vs base", across all the pull request's builds of the suite.
    pub pr_vs_base: Option<String>,
    /// The latest review: who made it ("Claude Code for Ada") and their note.
    pub review: Option<Shown>,
}

fn status_line(s: &Suite) -> String {
    match (s.state.as_str(), s.review_state.as_str()) {
        ("failed", _) => format!("failed: {}", s.error.as_deref().unwrap_or("see the build")),
        ("receiving" | "processing", _) => "comparing…".to_string(),
        (_, "pending") => "waiting for review".to_string(),
        (_, "approved" | "rejected") if s.review.is_some() && s.stats.changes() > 0 => {
            s.review.as_ref().map(Shown::line).unwrap_or_default()
        }
        (_, "approved" | "auto_approved") if s.stats.changes() > 0 => "approved".to_string(),
        (_, "rejected") => "rejected".to_string(),
        (_, "superseded") => "superseded by a newer build".to_string(),
        (_, "closed") => "closed without review".to_string(),
        _ if s.stats.changes() == 0 => "no changes".to_string(),
        _ => s.review_state.replace('_', " "),
    }
}

fn counts(stats: &Stats) -> String {
    let parts: Vec<String> = [
        (stats.changed, "changed"),
        (stats.added, "added"),
        (stats.removed, "removed"),
        (stats.failed, "failed"),
        (stats.unchanged, "unchanged"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, label)| format!("{n} {label}"))
    .collect();
    if parts.is_empty() { "nothing sent".to_string() } else { parts.join(", ") }
}

fn builds_word(n: usize) -> String {
    if n == 1 { "1 build".to_string() } else { format!("{n} builds") }
}

/// The comment's Markdown. `request` is the forge's short name for a pull request: `PR` (GitHub), `MR` (GitLab).
#[must_use]
pub fn render(suites: &[Suite], request: &str) -> String {
    let mut out = vec![MARKER.to_string(), "### VisualCI".to_string(), String::new()];
    for s in suites {
        let suite = if s.name == "default" { String::new() } else { format!(" · {}", s.name) };
        out.push(format!(
            "**{}**{suite} · [build #{}]({}) · {} · {}",
            s.project,
            s.number,
            s.url,
            counts(&s.stats),
            status_line(s)
        ));
        if let Some(note) = s.review.as_ref().and_then(|r| r.note.as_deref()) {
            out.push(String::new());
            out.push(format!("> {}", note.replace('\n', " ")));
        }
        if let Some(line) = &s.pr_vs_base {
            out.push(String::new());
            out.push(format!("This {request} vs base: {line}"));
        }
        out.push(String::new());
        if !s.changes.is_empty() {
            out.push("| Snapshot | What changed | Close-up: before → after |".to_string());
            out.push("| --- | --- | --- |".to_string());
            for c in &s.changes {
                out.push(change_row(c));
            }
            if s.more_changes > 0 {
                let unstable =
                    if s.more_unstable > 0 { format!(" ({} unstable)", s.more_unstable) } else { String::new() };
                out.push(format!("| and {} more{unstable} in [the build]({}) | | |", s.more_changes, s.url));
            }
            out.push(String::new());
            if s.more_unstable > 0 || s.changes.iter().any(|c| c.unstable) {
                out.push(format!("<sub>{UNSTABLE}</sub>"));
                out.push(String::new());
            }
        }
        if !s.removed.is_empty() {
            let mut names: Vec<String> = s.removed.iter().map(|n| format!("`{n}`")).collect();
            if s.more_removed > 0 {
                names.push(format!("and {} more", s.more_removed));
            }
            out.push(format!("Removed: {}", names.join(", ")));
            out.push(String::new());
        }
    }
    out.push("<sub>Updated as builds change. Agents can review with VisualCI's MCP tools.</sub>".to_string());
    out.join("\n")
}

/// One changed snapshot's row: its name, state and links to the full images; its page with the changes boxed (or,
/// without a diff, the new image); and the close-up of its largest change.
fn change_row(c: &Change) -> String {
    let masked = match c.masked {
        0 => String::new(),
        1 => ", 1 masked area not compared".to_string(),
        n => format!(", {n} masked areas not compared"),
    };
    let unstable = if c.unstable { ", unstable" } else { "" };
    let mut name = format!("`{}` ({}{unstable}{masked})", c.name.replace('|', "\\|"), c.state);
    if c.kind == "text" {
        return format!("| {name} | text, see the build | – |");
    }
    let links: Vec<String> = match (&c.before, &c.after) {
        (Some(b), Some(a)) => vec![format!("[before]({b})"), format!("[after]({a})")],
        (None, Some(a)) => vec![format!("[image]({a})")],
        (Some(b), None) => vec![format!("[before]({b})")],
        (None, None) => Vec::new(),
    };
    if !links.is_empty() {
        name.push_str(&format!("<br><sub>{}</sub>", links.join(" · ")));
    }
    let img = |u: &str, w: u32| format!("<img src=\"{u}\" width=\"{w}\">");
    let mut page = c.boxed.as_deref().or(c.after.as_deref()).map_or_else(|| "–".to_string(), |u| img(u, 320));
    if c.text_only {
        page.push_str("<br><sub>The same pixels with other text: its text diff is in the build.</sub>");
    }
    if c.whole && c.boxed.is_some() {
        page.push_str("<br><sub>The whole image changed: before on the left, after on the right</sub>");
    }
    if c.moved && c.boxed.is_some() {
        page.push_str("<br><sub>Content below here moved</sub>");
    }
    if let (Some([first, last, height]), Some(_)) = (c.rows, &c.boxed) {
        page.push_str(&format!(
            "<br><sub>Rows {}–{} of {}: the page is too tall to show whole.</sub>",
            thousands(i64::from(first) + 1),
            thousands(i64::from(last)),
            thousands(i64::from(height))
        ));
    }
    let closeup =
        c.closeup.as_ref().map_or_else(|| "–".to_string(), |(b, a)| format!("{} {}", img(b, 160), img(a, 160)));
    format!("| {name} | {page} | {closeup} |")
}

/// The comment once its project is deleted: it replaces the builds and their images (which the purge deletes).
#[must_use]
pub fn render_deleted(project: &str, request: &str) -> String {
    [
        MARKER.to_string(),
        "### VisualCI".to_string(),
        String::new(),
        format!("**{project}** was deleted on VisualCI, so this {request}'s builds won't be reviewed there."),
    ]
    .join("\n")
}

/// Whether to post or update the pull request's comment: always when there's something to look at, or a comment to
/// update; when every suite is unchanged, only with the project's `comment_when_unchanged` on.
#[must_use]
pub fn posts(has_comment: bool, comment_when_unchanged: bool, suites: &[Suite]) -> bool {
    has_comment || comment_when_unchanged || !all_unchanged(suites)
}

/// Whether every suite's newest build has finished with nothing to look at: no changed, added, removed or failed
/// snapshots, and no error.
#[must_use]
pub fn all_unchanged(suites: &[Suite]) -> bool {
    suites.iter().all(|s| {
        s.state == "completed"
            && s.error.is_none()
            && s.stats.changed == 0
            && s.stats.added == 0
            && s.stats.removed == 0
            && s.stats.failed == 0
    })
}

/// "This PR vs base" for one suite of the pull request's changeset.
fn pr_vs_base(changes: &[changeset::Suite], name: &str) -> Option<String> {
    let c = changes.iter().find(|c| c.name == name)?;
    let parts: Vec<String> = ["changed", "added", "removed"]
        .into_iter()
        .map(|k| (c.count(k), k))
        .filter(|(n, _)| *n > 0)
        .map(|(n, k)| format!("{n} {k}"))
        .collect();
    let since = c.base_build.map_or_else(String::new, |n| format!(" since #{n}"));
    let pending = c.entries.iter().filter(|e| e.review == "pending").count();
    Some(if parts.is_empty() {
        format!("nothing{since}, across {}", builds_word(c.builds))
    } else {
        let waiting = if pending > 0 { format!(" · {pending} not approved yet") } else { String::new() };
        format!("{}{since}, across {}{waiting}", parts.join(", "), builds_word(c.builds))
    })
}

/// Each suite's newest CI build for this pull request (or the build it follows: [`crate::domain::changeset::covering`]), ready to render,
/// suites by name.
///
/// # Errors
/// On a database or blob store error.
pub async fn suites(project: &Project, org: &Organization, pr_number: i32) -> laravel::Result<Vec<Suite>> {
    let store = BlobStore::current().await?;
    let project_id = project.id;
    let all: Vec<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND pr_number = {pr_number} AND mode = 'ci' \
         ORDER BY id DESC"
    )
    .select_as()
    .await?;
    let changes = changeset::changeset(project, &Target::Pr(pr_number)).await?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for build in all.into_iter().filter(|b| seen.insert(b.name.clone())) {
        let build = crate::domain::changeset::covering(build).await?;
        let list = crate::domain::snapshots::of_build(build.id).await?;
        let mut changed: Vec<_> =
            list.iter().filter(|s| matches!(s.state.as_str(), "changed" | "added" | "failed")).collect();
        // Screenshots and PDFs first: they're what the images in the comment are for
        changed.sort_by_key(|s| (s.kind == "text", s.unstable.is_none(), s.state != "changed", s.name.clone()));
        let mut shown = Vec::new();
        for s in changed.iter().take(MAX_IMAGES) {
            let snapshot_id = s.id;
            let pages: Vec<SnapshotPage> =
                db::query!("SELECT * FROM snapshot_pages WHERE snapshot_id = {snapshot_id} ORDER BY position")
                    .select_as()
                    .await?;
            let page = pages.iter().find(|p| p.state == "changed").or(pages.first());
            let masked = match page.and_then(|p| p.diff_id) {
                Some(id) => crate::models::Diff::find(id)
                    .await?
                    .and_then(|d| crate::domain::diffs::result(&d))
                    .map_or(0, |r| r.masked.len()),
                None => 0,
            };
            let page_images = match page {
                Some(p) if s.kind != "text" => images(&store, p).await?,
                _ => PageImages::default(),
            };
            shown.push(Change {
                name: s.name.clone(),
                state: s.state.clone(),
                kind: s.kind.clone(),
                before: embed(&store, page.and_then(|p| p.base_image.as_ref())).await?,
                after: embed(&store, page.and_then(|p| p.head_image.as_ref())).await?,
                boxed: page_images.boxed,
                closeup: page_images.closeup,
                moved: page_images.moved,
                whole: page_images.whole,
                rows: page_images.rows,
                masked,
                text_only: s.kind != "text" && page.is_some_and(|p| p.state == "changed" && p.diff_id.is_none()),
                unstable: s.unstable.is_some(),
            });
        }
        let removed: Vec<String> = list.iter().filter(|s| s.state == "removed").map(|s| s.name.clone()).collect();
        out.push(Suite {
            project: format!("{}/{}", org.slug, project.slug),
            name: build.name.clone(),
            number: build.number,
            url: crate::http::api::builds::BuildResponse::new(&build, project, org).url,
            state: build.state.clone(),
            review_state: build.review_state.clone(),
            stats: stats(&build),
            error: build.error.clone(),
            more_changes: changed.len().saturating_sub(MAX_IMAGES),
            more_unstable: changed.iter().skip(MAX_IMAGES).filter(|s| s.unstable.is_some()).count(),
            changes: shown,
            more_removed: removed.len().saturating_sub(MAX_REMOVED),
            removed: removed.into_iter().take(MAX_REMOVED).collect(),
            pr_vs_base: pr_vs_base(&changes, &build.name),
            review: reviews::shown(build.id, 1).await?.into_iter().next(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// How long one post of a pull request's comment may hold it: GitHub's slowest answers (30 s each, `outbound`'s
/// deadline, for a read and a write) and then some. A post that dies early releases it at once.
const HOLD_SECONDS: i64 = 180;

/// Post or update VisualCI's comment on a CI build's pull request.
#[derive(Queueable)]
pub struct PostPrComment {
    pub build_id: i64,
}

#[job(
    name = "forge.pr_comment",
    // A window, not a count of runs: waiting for another post to the pull request or for the forge's rate limit
    // releases the job, and on a busy pull request (a build per suite, each posting) five releases came before the
    // post could run (5 Dec 2026, VISUALCI-PROD-SERVER-4). Errors still end it after five
    retry_for = 2.hours(),
    max_errors = 5,
    backoff = [10.seconds(), 1.minutes(), 5.minutes()],
    debounce_for = 5.seconds(),
    max_wait = 1.minutes()
)]
impl PostPrComment {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        use laravel::time::ToSpan;
        let build_id = self.build_id;
        let Some(build) = Build::find(build_id).await? else { return Ok(()) };
        // A merge queue entry's build posts to its pull request's comment (`queue_notice`)
        let pr_number = build.pr_number.or_else(|| crate::domain::merge_queue::queued_pr(&build.branch));
        let Some(pr_number) = pr_number.filter(|_| build.mode == "ci") else { return Ok(()) };
        let project_id = build.project_id;
        // One post at a time per project and pull request (builds of two suites post to the same comment), the
        // comment's row read and written under the lock. The lock is a row in the cache store, taken and released in
        // statements of their own, so the posts to the forge run outside any transaction and hold no database
        // connection or lock while they wait for GitHub.
        let posted =
            laravel::cache::lock(&format!("forge.pr_comment:{project_id}:{pr_number}"), HOLD_SECONDS.seconds())?
                .block(10.seconds())
                .get(|| super::calls::in_job("forge.pr_comment", post(project_id, pr_number, build_id)))
                .await;
        match posted {
            // Another post to this pull request is still going: try again once it's done
            Err(e) if e.is::<laravel::cache::LockTimeout>() => {
                attempt.release(10.seconds());
                Ok(())
            }
            Err(e) if e.downcast_ref::<RateLimited>().is_some() => {
                let wait = e.downcast_ref::<RateLimited>().map(|r| r.retry_in).unwrap_or_default();
                tracing::warn!(build_id, error = %e, "the forge's rate limit: posting the comment later");
                attempt.release(wait);
                Ok(())
            }
            // Without permission to comment (403), retrying won't help: it waits for the installation's owner
            Err(e) if e.downcast_ref::<Refused>().is_some_and(|r| r.status == 403) => {
                tracing::warn!(build_id, error = %e, "no permission to comment on the pull request");
                Ok(())
            }
            // Nor will it when the pull request can't take the comment: fail once, saying why
            Err(e) if e.downcast_ref::<Refused>().is_some_and(|r| hopeless(r.status)) => {
                attempt.fail(e.context(format!(
                    "build {build_id}'s comment on pull request {pr_number} won't post on a retry: the pull request \
                     or its repository is gone or out of the app's reach (404), it takes no comments (410), or its \
                     conversation is locked or the comment was refused (422)"
                )));
                Ok(())
            }
            other => other,
        }
    }

    fn debounce_id(&self) -> i64 {
        self.build_id
    }
}

/// Whether the forge's refusal of a comment is one a retry can't change.
#[must_use]
pub fn hopeless(status: u16) -> bool {
    matches!(status, 404 | 410 | 422)
}

/// Post or update the comment on a project's pull request. Run under the pull request's lock.
async fn post(project_id: i64, pr_number: i32, build_id: i64) -> laravel::Result<()> {
    let project = Project::find_or_fail(project_id).await?;
    let Some((target, repository)) = report::target(&project).await? else { return Ok(()) };
    let org = Organization::find_or_fail(project.organization_id).await?;
    let request = if repository.forge == ForgeKind::Gitlab { "MR" } else { "PR" };
    let existing = db::query!(
        "SELECT forge_comment_id, body_sha256 FROM pr_comments WHERE project_id = {project_id} AND pr_number = {pr_number}"
    )
    .select_one()
    .await?;
    let existing: Option<(String, Option<String>)> = match existing {
        Some(r) => Some((r.try_get("forge_comment_id")?, r.try_get("body_sha256")?)),
        None => None,
    };
    // A deleted project's comment says so, and a pull request without one gets none
    let body = if project.deleted_at.is_some() {
        if existing.is_none() {
            return Ok(());
        }
        render_deleted(&format!("{}/{}", org.slug, project.slug), request)
    } else {
        let suites = suites(&project, &org, pr_number).await?;
        let queue = super::queue_notice::lines(&project, &org, pr_number).await?;
        // Nothing changed: the check says so, and a comment would only fill people's inboxes. One already there (an
        // earlier build had changes) is still updated, to show the pull request is clean now. A queue entry waiting
        // for review always posts: nothing else tells anyone
        if queue.is_empty() && !posts(existing.is_some(), project.comment_when_unchanged, &suites) {
            return Ok(());
        }
        super::queue_notice::with_queue(render(&suites, request), &queue)
    };
    let hash = body_hash(&body);
    if existing.as_ref().and_then(|e| e.1.as_deref()) == Some(hash.as_str()) {
        return Ok(());
    }
    let id =
        report::upsert_comment(&target, &repository, pr_number, existing.as_ref().map(|e| e.0.as_str()), &body).await?;
    tracing::debug!(build_id, pr_number, comment = id, "posted the pull request comment");
    db::query!(
        "INSERT INTO pr_comments (project_id, pr_number, forge_comment_id, body_sha256, created_at, updated_at) \
         VALUES ({project_id}, {pr_number}, {id}, {hash}, now(), now()) \
         ON CONFLICT (project_id, pr_number) DO UPDATE SET forge_comment_id = EXCLUDED.forge_comment_id, \
           body_sha256 = EXCLUDED.body_sha256, updated_at = now()"
    )
    .insert()
    .await?;
    Ok(())
}

/// The comment's hash, to skip posting a body the forge already shows: its images' signed URLs left out (their
/// signatures change with every render, and the images behind them don't).
#[must_use]
pub fn body_hash(body: &str) -> String {
    static SIGNED: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(https?://[^\s()<>\x22']+?)\?[^\s()<>\x22']*").unwrap());
    hex::encode(sha2::Sha256::digest(SIGNED.replace_all(body, "$1").as_bytes()))
}
