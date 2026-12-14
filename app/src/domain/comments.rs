//! Comment threads pinned to pixels. A thread is on one snapshot (name and platform) of a project's branch, so it
//! follows the branch: it shows on every newer build of that snapshot there. It's pinned to a point, a box or the whole
//! image, on a page's base or head side (coordinates in that image's pixels). An open thread blocks approving its
//! snapshot ([`open_on`]), so a person's question stops an agent's approval until someone answers and resolves it.
//!
//! A build-level thread ([`start_on_build`]) is a reviewer's note on a whole build: the comment of a rejection that
//! names no snapshots. It has no snapshot ([`BUILD_LEVEL`]), follows the branch too, and while it's open it blocks
//! approving any change on the branch, so the note is answered once, not once per snapshot (sc-11779: a rejection of
//! a 20-change build made 20 threads, each to resolve).

use std::collections::HashMap;

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use serde::Deserialize;

use crate::models::{Build, Comment, CommentThread, Snapshot, User};

/// Where a thread is pinned, in pixels of the pinned side's own image (base or head), from its top left. Pixels, not
/// fractions: when a full-page screenshot grows at the bottom in a later build of the branch, a pin stays on the same
/// content. They're also the units of the regions `get_snapshot` gives.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Anchor {
    /// The whole image.
    Image,
    /// A point.
    Point { x: f64, y: f64 },
    /// A box: its top left corner, width and height.
    Box { x: f64, y: f64, w: f64, h: f64 },
}

impl Anchor {
    /// # Errors
    /// A message when it isn't inside the image (`size` is the image's width and height, when known).
    pub fn validate(&self, size: Option<(f64, f64)>) -> Result<(), String> {
        let (w_max, h_max) = size.unwrap_or((f64::MAX, f64::MAX));
        let within = |x: f64, y: f64| x >= 0.0 && y >= 0.0 && x <= w_max && y <= h_max;
        let ok = match self {
            Self::Image => true,
            Self::Point { x, y } => within(*x, *y),
            Self::Box { x, y, w, h } => *w > 0.0 && *h > 0.0 && within(*x, *y) && within(x + w, y + h),
        };
        if ok {
            return Ok(());
        }
        Err(match size {
            Some((w, h)) => format!("the anchor is outside the image: it's {w}×{h} pixels, from the top left"),
            None => "anchor coordinates are pixels from the image's top left, so they can't be negative".into(),
        })
    }

    fn json(&self) -> serde_json::Value {
        match self {
            Self::Image => serde_json::json!({ "kind": "image" }),
            Self::Point { x, y } => serde_json::json!({ "kind": "point", "x": x, "y": y }),
            Self::Box { x, y, w, h } => serde_json::json!({ "kind": "box", "x": x, "y": y, "w": w, "h": h }),
        }
    }
}

/// The pixel size of one side of a snapshot's page, when it has an image there.
async fn image_size(snapshot: &Snapshot, page: i32, side: &str) -> laravel::Result<Option<(f64, f64)>> {
    let pages = super::pages::of_many(None, &[snapshot]).await?;
    let row = pages.get(&snapshot.id).and_then(|p| p.iter().find(|r| r.position == page)).cloned();
    let sha = row.and_then(|r| if side == "base" { r.base_image } else { r.head_image });
    let Some(sha) = sha else { return Ok(None) };
    let blob = crate::models::Blob::find(sha).await?;
    Ok(blob.and_then(|b| Some((f64::from(b.width?), f64::from(b.height?)))))
}

/// Who wrote a comment: a person in the web app, or an agent (MCP or the API) acting for one or for a project token.
#[derive(Debug, Clone)]
pub struct Author {
    pub user_id: Option<i64>,
    /// Whether an agent wrote it: one may give no name (`agent` None), and the page shows "An agent".
    pub by_agent: bool,
    /// The agent's name, when it gave one.
    pub agent: Option<String>,
}

impl Author {
    const fn kind(&self) -> &'static str {
        if self.by_agent { "agent" } else { "person" }
    }
}

/// Where a new thread goes.
#[derive(Debug, Clone)]
pub struct Place {
    pub page: Option<i32>,
    pub side: String,
    pub anchor: Anchor,
}

const MAX_BODY: usize = 10_000;

fn clean_body(body: &str) -> Result<String, String> {
    let body = body.trim();
    if body.is_empty() || body.len() > MAX_BODY {
        return Err(format!("a comment is 1 to {MAX_BODY} characters of Markdown"));
    }
    Ok(body.to_string())
}

async fn add_comment(thread_id: i64, author: &Author, body: String) -> laravel::Result<Comment> {
    create!(Comment {
        pid: laravel::str::uuid7(),
        thread_id: thread_id,
        user_id: author.user_id,
        author_kind: author.kind(),
        agent: author.agent.clone(),
        body: body,
    })
    .await
}

/// Start a thread on a build's snapshot.
///
/// # Errors
/// `Ok(Err(message))` for a bad anchor, side or body; `Err` on a database error.
pub async fn start(
    build: &Build,
    snapshot: &Snapshot,
    place: &Place,
    author: &Author,
    body: &str,
) -> laravel::Result<Result<CommentThread, String>> {
    if !matches!(place.side.as_str(), "base" | "head") {
        return Ok(Err("side is base or head".into()));
    }
    // A pin is on one page: a single image's, unless the caller names another.
    let page = match (&place.anchor, place.page) {
        (Anchor::Image, p) => p,
        (_, Some(p)) => Some(p),
        (_, None) => Some(0),
    };
    let size = match page {
        Some(p) => image_size(snapshot, p, &place.side).await?,
        None => None,
    };
    if let Err(m) = place.anchor.validate(size) {
        return Ok(Err(m));
    }
    let at =
        Pinned { name: &snapshot.name, platform: &snapshot.platform, page, side: &place.side, anchor: &place.anchor };
    create_thread(build, &at, author, body).await
}

/// Where a new thread is: its snapshot (none for a build's, [`BUILD_LEVEL`]) and its pin.
struct Pinned<'a> {
    name: &'a str,
    platform: &'a str,
    page: Option<i32>,
    side: &'a str,
    anchor: &'a Anchor,
}

/// A new thread on a build's branch, with its first comment.
async fn create_thread(
    build: &Build,
    at: &Pinned<'_>,
    author: &Author,
    body: &str,
) -> laravel::Result<Result<CommentThread, String>> {
    let body = match clean_body(body) {
        Ok(b) => b,
        Err(m) => return Ok(Err(m)),
    };
    let thread = db::transaction(async |_| {
        let thread = create!(CommentThread {
            pid: laravel::str::uuid7(),
            project_id: build.project_id,
            branch: build.branch.as_str(),
            snapshot_name: at.name,
            platform: at.platform,
            page: at.page,
            side: at.side,
            anchor: at.anchor.json(),
            build_id: Some(build.id),
            resolved_at: None,
            resolved_by: None,
        })
        .await?;
        add_comment(thread.id, author, body.clone()).await?;
        Ok(thread)
    })
    .await?;
    Ok(Ok(thread))
}

/// A build-level thread's snapshot name: none (a snapshot's name is never empty).
pub const BUILD_LEVEL: &str = "";

/// Whether a thread is a build's, not a snapshot's.
#[must_use]
pub fn is_build_level(t: &CommentThread) -> bool {
    t.snapshot_name == BUILD_LEVEL
}

/// Whether an open thread holds approvals on a build of `branch`: a snapshot's thread wherever it's open (a merge queue
/// build checks its pull requests' branches too), a build-level note only on its own branch. A pull request's note
/// never holds its merge queue build.
#[must_use]
pub fn holds(t: &CommentThread, branch: &str) -> bool {
    !is_build_level(t) || t.branch == branch
}

/// Start a build-level thread: a note on the whole build, for its branch.
///
/// # Errors
/// `Ok(Err(message))` for a bad body; `Err` on a database error.
pub async fn start_on_build(
    build: &Build,
    author: &Author,
    body: &str,
) -> laravel::Result<Result<CommentThread, String>> {
    let at = Pinned { name: BUILD_LEVEL, platform: "", page: None, side: "head", anchor: &Anchor::Image };
    create_thread(build, &at, author, body).await
}

/// A branch's open build-level threads.
///
/// # Errors
/// On a database error.
pub async fn open_on_build(project_id: i64, branch: &str) -> laravel::Result<Vec<CommentThread>> {
    CommentThread::query()
        .filter(
            CommentThread::project_id.eq(project_id)
                & CommentThread::branch.eq(branch)
                & CommentThread::snapshot_name.eq(BUILD_LEVEL)
                & CommentThread::resolved_at.is_null(),
        )
        .order_by(CommentThread::id.asc())
        .get()
        .await
}

/// Resolve a branch's open build-level threads, as a review that answers them approves (`review` with `resolve`).
///
/// # Errors
/// On a database error.
pub async fn resolve_on_build(build: &Build, user_id: Option<i64>, agent: Option<&str>) -> laravel::Result<()> {
    for t in open_on_build(build.project_id, &build.branch).await? {
        resolve(t, true, user_id, agent).await?;
    }
    Ok(())
}

/// The thread with this id in a project.
///
/// # Errors
/// On a database error.
pub async fn thread(project_id: i64, pid: Uuid) -> laravel::Result<Option<CommentThread>> {
    CommentThread::query().filter(CommentThread::pid.eq(pid) & CommentThread::project_id.eq(project_id)).first().await
}

/// Reply in a thread (and reopen it, if it was resolved: a new question needs an answer).
///
/// # Errors
/// `Ok(Err(message))` for a bad body; `Err` on a database error.
pub async fn reply(mut thread: CommentThread, author: &Author, body: &str) -> laravel::Result<Result<Comment, String>> {
    let body = match clean_body(body) {
        Ok(b) => b,
        Err(m) => return Ok(Err(m)),
    };
    let comment = add_comment(thread.id, author, body).await?;
    update!(thread { resolved_at: None, resolved_by: None, resolved_agent: None }).await?;
    Ok(Ok(comment))
}

/// A comment in a project, with its thread.
///
/// # Errors
/// On a database error.
pub async fn comment(project_id: i64, pid: Uuid) -> laravel::Result<Option<(Comment, CommentThread)>> {
    let Some(c) = Comment::query().filter(Comment::pid.eq(pid)).first().await? else { return Ok(None) };
    let t = CommentThread::find(c.thread_id).await?.filter(|t| t.project_id == project_id);
    Ok(t.map(|t| (c, t)))
}

/// Whether `author` wrote the comment: the same person, or, for an agent's comment made with a project token (no
/// person), the project's tokens. Never a person's comment whose account is gone: that stays theirs, for an admin to
/// delete.
#[must_use]
pub fn wrote(c: &Comment, author: &Author) -> bool {
    match c.user_id {
        Some(id) => author.user_id == Some(id),
        None => author.user_id.is_none() && c.author_kind == "agent",
    }
}

/// Edit a comment (its author only).
///
/// # Errors
/// `Ok(Err(message))` when it's someone else's or the body is bad; `Err` on a database error.
pub async fn edit(mut c: Comment, author: &Author, body: &str) -> laravel::Result<Result<Comment, String>> {
    if !wrote(&c, author) {
        return Ok(Err("only its author can edit a comment".into()));
    }
    let body = match clean_body(body) {
        Ok(b) => b,
        Err(m) => return Ok(Err(m)),
    };
    update!(c { body }).await?;
    Ok(Ok(c))
}

/// Delete a comment (its author, or an admin). A thread left with no comments goes too. Returns whether the thread
/// went.
///
/// # Errors
/// `Ok(Err(message))` when it's someone else's and the caller isn't an admin; `Err` on a database error.
pub async fn delete(c: Comment, author: &Author, admin: bool) -> laravel::Result<Result<bool, String>> {
    if !wrote(&c, author) && !admin {
        return Ok(Err("only its author or an admin can delete a comment".into()));
    }
    let (id, thread_id) = (c.id, c.thread_id);
    db::query!("DELETE FROM comments WHERE id = {id}").delete().await?;
    let left = Comment::query().filter(Comment::thread_id.eq(thread_id)).count().await?;
    if left == 0 {
        db::query!("DELETE FROM comment_threads WHERE id = {thread_id}").delete().await?;
        return Ok(Ok(true));
    }
    Ok(Ok(false))
}

/// Resolve a thread, recording its person and the agent that named itself (`agent`), or reopen it.
///
/// # Errors
/// On a database error.
pub async fn resolve(
    mut thread: CommentThread,
    resolved: bool,
    user_id: Option<i64>,
    agent: Option<&str>,
) -> laravel::Result<CommentThread> {
    let resolved_at = resolved.then(|| laravel::now().timestamp());
    let resolved_by = if resolved { user_id } else { None };
    let resolved_agent = if resolved { super::reviews::agent_name(agent) } else { None };
    update!(thread { resolved_at, resolved_by, resolved_agent }).await?;
    Ok(thread)
}

/// The open threads on these snapshots (name, platform) of a project's branch, and its open build-level threads (first),
/// which block every change on it.
///
/// # Errors
/// On a database error.
pub async fn open_on(
    project_id: i64,
    branch: &str,
    snapshots: &[(String, String)],
) -> laravel::Result<Vec<CommentThread>> {
    if snapshots.is_empty() {
        return Ok(vec![]);
    }
    let names: Vec<String> = snapshots.iter().map(|(n, _)| n.clone()).collect();
    let rows: Vec<CommentThread> = db::query!(
        "SELECT * FROM comment_threads WHERE project_id = {project_id} AND branch = {branch} AND resolved_at IS NULL \
           AND (snapshot_name IN ({...names}) OR snapshot_name = {BUILD_LEVEL}) \
         ORDER BY snapshot_name <> {BUILD_LEVEL}, id"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .filter(|t| is_build_level(t) || snapshots.iter().any(|(n, p)| &t.snapshot_name == n && &t.platform == p))
        .collect())
}

/// A thread's first comment's first line, to name it in a refusal.
///
/// # Errors
/// On a database error.
pub async fn first_line(thread_id: i64) -> laravel::Result<String> {
    let c = Comment::query().filter(Comment::thread_id.eq(thread_id)).order_by(Comment::id.asc()).first().await?;
    Ok(c.map(|c| c.body.lines().next().unwrap_or_default().chars().take(120).collect()).unwrap_or_default())
}

/// Threads (with their comments) for a project's branch, on one snapshot or all of them, open only unless
/// `include_resolved`.
///
/// # Errors
/// On a database error.
pub async fn list(
    project_id: i64,
    branch: &str,
    snapshot: Option<(&str, &str)>,
    include_resolved: bool,
) -> laravel::Result<Vec<serde_json::Value>> {
    let mut q =
        CommentThread::query().filter(CommentThread::project_id.eq(project_id) & CommentThread::branch.eq(branch));
    if let Some((name, platform)) = snapshot {
        q = q.filter(CommentThread::snapshot_name.eq(name) & CommentThread::platform.eq(platform));
    }
    if !include_resolved {
        q = q.filter(CommentThread::resolved_at.is_null());
    }
    let threads = q.order_by(CommentThread::id.asc()).get().await?;
    let ids: Vec<i64> = threads.iter().map(|t| t.id).collect();
    let all = if ids.is_empty() {
        Vec::new()
    } else {
        Comment::query().filter(Comment::thread_id.is_in(ids)).order_by(Comment::id.asc()).get().await?
    };
    let user_ids: Vec<i64> = all.iter().filter_map(|c| c.user_id).collect();
    let people: HashMap<i64, String> = if user_ids.is_empty() {
        HashMap::new()
    } else {
        User::query().filter(User::id.is_in(user_ids)).get().await?.into_iter().map(|u| (u.id, u.name)).collect()
    };
    let build_ids: Vec<i64> = threads.iter().filter_map(|t| t.build_id).collect();
    let mut build_numbers: HashMap<i64, i32> = HashMap::new();
    let mut drawn_on: HashMap<(i64, String, String), Uuid> = HashMap::new();
    if !build_ids.is_empty() {
        for b in Build::query().filter(Build::id.is_in(build_ids.clone())).get().await? {
            build_numbers.insert(b.id, b.number);
        }
        // Each thread's snapshot in the build it was drawn on (its own row, or one it reads from an earlier build), so
        // the web app can link there.
        let names: Vec<String> = threads.iter().map(|t| t.snapshot_name.clone()).collect();
        let rows = db::query!(
            "SELECT build_id, name, platform, pid FROM effective_snapshots \
             WHERE build_id IN ({...build_ids}) AND name IN ({...names})"
        )
        .select()
        .await?;
        for r in rows {
            drawn_on.insert((r.try_get("build_id")?, r.try_get("name")?, r.try_get("platform")?), r.try_get("pid")?);
        }
    }
    Ok(threads
        .iter()
        .map(|t| {
            let list: Vec<serde_json::Value> = all
                .iter()
                .filter(|c| c.thread_id == t.id)
                .map(|c| {
                    let person = c.user_id.and_then(|id| people.get(&id)).cloned();
                    serde_json::json!({
                        "id": c.pid, "author": { "kind": c.author_kind, "name": person, "agent": c.agent },
                        "body": c.body, "created_at": c.created_at.to_string(), "updated_at": c.updated_at.to_string(),
                    })
                })
                .collect();
            if is_build_level(t) {
                return serde_json::json!({
                    "id": t.pid, "scope": "build", "snapshot": null,
                    "started_in_build": t.build_id.and_then(|id| build_numbers.get(&id)),
                    "resolved": t.resolved_at.is_some(), "resolved_at": t.resolved_at.map(|d| d.to_string()),
                    "comments": list,
                });
            }
            serde_json::json!({
                "id": t.pid, "scope": "snapshot", "snapshot": t.snapshot_name, "platform": t.platform, "page": t.page,
                "side": t.side, "anchor": t.anchor, "started_in_build": t.build_id.and_then(|id| build_numbers.get(&id)),
                "started_in_snapshot": t.build_id.and_then(|id| drawn_on.get(&(id, t.snapshot_name.clone(), t.platform.clone()))),
                "resolved": t.resolved_at.is_some(), "resolved_at": t.resolved_at.map(|d| d.to_string()),
                "comments": list,
            })
        })
        .collect())
}

/// The project's branches with open threads, and how many each: for `whoami` and `get_build`.
///
/// # Errors
/// On a database error.
pub async fn open_by_branch(project_id: i64) -> laravel::Result<Vec<(String, i64)>> {
    let rows = db::query!(
        "SELECT branch, COUNT(*)::BIGINT AS open FROM comment_threads WHERE project_id = {project_id} \
           AND resolved_at IS NULL GROUP BY branch ORDER BY branch"
    )
    .select()
    .await?;
    Ok(rows
        .iter()
        .filter_map(|r| Some((r.try_get::<String>("branch").ok()?, r.try_get::<i64>("open").ok()?)))
        .collect())
}
