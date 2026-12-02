//! Comment threads pinned to pixels. A thread is on one snapshot (name and platform) of a project's branch, so it
//! follows the branch: it shows on every newer build of that snapshot there. It's pinned to a point, a box or the
//! whole image, on a page's base or head side (coordinates in that image's pixels, so a pin stays on its content when a
//! later build's screenshot grows at the bottom). An open
//! thread blocks approving its snapshot (`open_on`), so a person's question stops an agent's approval until someone
//! answers and resolves it. See "Comment threads" in docs/design.md.

use loco_rs::prelude::*;
use serde::Deserialize;

use super::_entities::{builds, users};
pub use super::_entities::{comment_threads, comments};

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
async fn image_size(
    db: &impl ConnectionTrait,
    snapshot: &super::snapshots::Model,
    page: i32,
    side: &str,
) -> ModelResult<Option<(f64, f64)>> {
    use super::_entities::blobs;
    let pages = super::snapshot_pages::of_many(db, None, &[snapshot], false)
        .await
        .map_err(|e| ModelError::Message(e.to_string()))?;
    let row = pages.get(&snapshot.id).and_then(|p| p.iter().find(|r| r.position == page)).cloned();
    let sha = row.and_then(|r| if side == "base" { r.base_image } else { r.head_image });
    let Some(sha) = sha else { return Ok(None) };
    let blob = blobs::Entity::find_by_id(sha).one(db).await?;
    Ok(blob.and_then(|b| Some((f64::from(b.width?), f64::from(b.height?)))))
}

/// Who wrote a comment: a person in the web app, or an agent (MCP or the API) acting for one or for a project token.
#[derive(Debug, Clone)]
pub struct Author {
    pub user_id: Option<i64>,
    pub agent: Option<String>,
}

impl Author {
    const fn kind(&self) -> &'static str {
        if self.agent.is_some() { "agent" } else { "person" }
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

fn clean_body(body: &str) -> ModelResult<String> {
    let body = body.trim();
    if body.is_empty() || body.len() > MAX_BODY {
        return Err(ModelError::Message(format!("a comment is 1 to {MAX_BODY} characters of Markdown")));
    }
    Ok(body.to_string())
}

async fn add_comment(
    db: &impl ConnectionTrait,
    thread_id: i64,
    author: &Author,
    body: &str,
) -> ModelResult<comments::Model> {
    Ok(comments::ActiveModel {
        pid: Set(Uuid::new_v4()),
        thread_id: Set(thread_id),
        user_id: Set(author.user_id),
        author_kind: Set(author.kind().to_string()),
        agent: Set(author.agent.clone()),
        body: Set(clean_body(body)?),
        ..Default::default()
    }
    .insert(db)
    .await?)
}

/// Start a thread on a build's snapshot.
///
/// # Errors
/// `Message` for a bad anchor, side or body; database errors.
pub async fn start(
    db: &DatabaseConnection,
    build: &builds::Model,
    snapshot: &super::snapshots::Model,
    place: &Place,
    author: &Author,
    body: &str,
) -> ModelResult<comment_threads::Model> {
    if !matches!(place.side.as_str(), "base" | "head") {
        return Err(ModelError::Message("side is base or head".into()));
    }
    // A pin is on one page: a single image's, unless the caller names another.
    let page = match (&place.anchor, place.page) {
        (Anchor::Image, p) => p,
        (_, Some(p)) => Some(p),
        (_, None) => Some(0),
    };
    let size = match page {
        Some(p) => image_size(db, snapshot, p, &place.side).await?,
        None => None,
    };
    place.anchor.validate(size).map_err(ModelError::Message)?;
    clean_body(body)?;
    let txn = db.begin().await?;
    let thread = comment_threads::ActiveModel {
        pid: Set(Uuid::new_v4()),
        project_id: Set(build.project_id),
        branch: Set(build.branch.clone()),
        snapshot_name: Set(snapshot.name.clone()),
        platform: Set(snapshot.platform.clone()),
        page: Set(page),
        side: Set(place.side.clone()),
        anchor: Set(place.anchor.json()),
        build_id: Set(Some(build.id)),
        ..Default::default()
    }
    .insert(&txn)
    .await?;
    add_comment(&txn, thread.id, author, body).await?;
    txn.commit().await?;
    Ok(thread)
}

/// The thread with this id in a project.
///
/// # Errors
/// `EntityNotFound` when there's none.
pub async fn thread(db: &impl ConnectionTrait, project_id: i64, pid: Uuid) -> ModelResult<comment_threads::Model> {
    comment_threads::Entity::find()
        .filter(comment_threads::Column::Pid.eq(pid))
        .filter(comment_threads::Column::ProjectId.eq(project_id))
        .one(db)
        .await?
        .ok_or(ModelError::EntityNotFound)
}

/// Reply in a thread (and reopen it, if it was resolved: a new question needs an answer).
///
/// # Errors
/// `Message` for a bad body; database errors.
pub async fn reply(
    db: &DatabaseConnection,
    thread: comment_threads::Model,
    author: &Author,
    body: &str,
) -> ModelResult<comments::Model> {
    let comment = add_comment(db, thread.id, author, body).await?;
    let mut a = thread.into_active_model();
    a.resolved_at = Set(None);
    a.resolved_by = Set(None);
    a.updated_at = Set(chrono::Utc::now().into());
    a.update(db).await?;
    Ok(comment)
}

/// A comment in a project, with its thread.
///
/// # Errors
/// `EntityNotFound` when there's none.
pub async fn comment(
    db: &impl ConnectionTrait,
    project_id: i64,
    pid: Uuid,
) -> ModelResult<(comments::Model, comment_threads::Model)> {
    let c = comments::Entity::find()
        .filter(comments::Column::Pid.eq(pid))
        .one(db)
        .await?
        .ok_or(ModelError::EntityNotFound)?;
    let t = comment_threads::Entity::find_by_id(c.thread_id)
        .one(db)
        .await?
        .filter(|t| t.project_id == project_id)
        .ok_or(ModelError::EntityNotFound)?;
    Ok((c, t))
}

/// Whether `author` wrote the comment: the same person, or, for an agent's comment made with a project token (no
/// person), the project's tokens. Never a person's comment whose account is gone (its user is cleared): that stays
/// theirs, for an admin to delete.
#[must_use]
pub fn wrote(c: &comments::Model, author: &Author) -> bool {
    match c.user_id {
        Some(id) => author.user_id == Some(id),
        None => author.user_id.is_none() && c.author_kind == "agent",
    }
}

/// Edit a comment (its author only).
///
/// # Errors
/// `Message` when it's someone else's or the body is bad.
pub async fn edit(
    db: &DatabaseConnection,
    c: comments::Model,
    author: &Author,
    body: &str,
) -> ModelResult<comments::Model> {
    if !wrote(&c, author) {
        return Err(ModelError::Message("only its author can edit a comment".into()));
    }
    let mut a = c.into_active_model();
    a.body = Set(clean_body(body)?);
    a.updated_at = Set(chrono::Utc::now().into());
    Ok(a.update(db).await?)
}

/// Delete a comment (its author, or an admin). A thread left with no comments goes too. Returns whether the thread
/// went.
///
/// # Errors
/// `Message` when it's someone else's and the caller isn't an admin.
pub async fn delete(db: &DatabaseConnection, c: comments::Model, author: &Author, admin: bool) -> ModelResult<bool> {
    if !wrote(&c, author) && !admin {
        return Err(ModelError::Message("only its author or an admin can delete a comment".into()));
    }
    let thread_id = c.thread_id;
    c.delete(db).await?;
    let left = comments::Entity::find().filter(comments::Column::ThreadId.eq(thread_id)).count(db).await?;
    if left == 0 {
        comment_threads::Entity::delete_by_id(thread_id).exec(db).await?;
        return Ok(true);
    }
    Ok(false)
}

/// Resolve a thread, or reopen it.
///
/// # Errors
/// On a database error.
pub async fn resolve(
    db: &DatabaseConnection,
    thread: comment_threads::Model,
    resolved: bool,
    user_id: Option<i64>,
) -> ModelResult<comment_threads::Model> {
    let mut a = thread.into_active_model();
    a.resolved_at = Set(resolved.then(|| chrono::Utc::now().into()));
    a.resolved_by = Set(if resolved { user_id } else { None });
    a.updated_at = Set(chrono::Utc::now().into());
    Ok(a.update(db).await?)
}

/// The open threads on these snapshots (name, platform) of a project's branch.
///
/// # Errors
/// On a database error.
pub async fn open_on(
    db: &impl ConnectionTrait,
    project_id: i64,
    branch: &str,
    snapshots: &[(String, String)],
) -> ModelResult<Vec<comment_threads::Model>> {
    if snapshots.is_empty() {
        return Ok(vec![]);
    }
    let names: Vec<String> = snapshots.iter().map(|(n, _)| n.clone()).collect();
    let rows = comment_threads::Entity::find()
        .filter(comment_threads::Column::ProjectId.eq(project_id))
        .filter(comment_threads::Column::Branch.eq(branch))
        .filter(comment_threads::Column::ResolvedAt.is_null())
        .filter(comment_threads::Column::SnapshotName.is_in(names))
        .order_by_asc(comment_threads::Column::Id)
        .all(db)
        .await?;
    Ok(rows.into_iter().filter(|t| snapshots.iter().any(|(n, p)| &t.snapshot_name == n && &t.platform == p)).collect())
}

/// A thread's first comment's first line, to name it in a refusal.
///
/// # Errors
/// On a database error.
pub async fn first_line(db: &impl ConnectionTrait, thread_id: i64) -> ModelResult<String> {
    let c = comments::Entity::find()
        .filter(comments::Column::ThreadId.eq(thread_id))
        .order_by_asc(comments::Column::Id)
        .one(db)
        .await?;
    Ok(c.map(|c| c.body.lines().next().unwrap_or_default().chars().take(120).collect()).unwrap_or_default())
}

/// Threads (with their comments) for a project's branch, on one snapshot or all of them, open only unless
/// `include_resolved`.
///
/// # Errors
/// On a database error.
pub async fn list(
    db: &impl ConnectionTrait,
    project_id: i64,
    branch: &str,
    snapshot: Option<(&str, &str)>,
    include_resolved: bool,
) -> ModelResult<Vec<serde_json::Value>> {
    let mut q = comment_threads::Entity::find()
        .filter(comment_threads::Column::ProjectId.eq(project_id))
        .filter(comment_threads::Column::Branch.eq(branch));
    if let Some((name, platform)) = snapshot {
        q = q
            .filter(comment_threads::Column::SnapshotName.eq(name))
            .filter(comment_threads::Column::Platform.eq(platform));
    }
    if !include_resolved {
        q = q.filter(comment_threads::Column::ResolvedAt.is_null());
    }
    let threads = q.order_by_asc(comment_threads::Column::Id).all(db).await?;
    let ids: Vec<i64> = threads.iter().map(|t| t.id).collect();
    let all = comments::Entity::find()
        .filter(comments::Column::ThreadId.is_in(ids))
        .order_by_asc(comments::Column::Id)
        .all(db)
        .await?;
    let user_ids: Vec<i64> = all.iter().filter_map(|c| c.user_id).collect();
    let people: std::collections::HashMap<i64, users::Model> = users::Entity::find()
        .filter(users::Column::Id.is_in(user_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|u| (u.id, u))
        .collect();
    let build_ids: Vec<i64> = threads.iter().filter_map(|t| t.build_id).collect();
    let build_numbers: std::collections::HashMap<i64, i32> = builds::Entity::find()
        .filter(builds::Column::Id.is_in(build_ids.clone()))
        .all(db)
        .await?
        .into_iter()
        .map(|b| (b.id, b.number))
        .collect();
    // Each thread's snapshot in the build it was drawn on, so the web app can link there.
    let names: Vec<String> = threads.iter().map(|t| t.snapshot_name.clone()).collect();
    let drawn_on: std::collections::HashMap<(i64, String, String), Uuid> = db
        .query_all_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "SELECT build_id, name, platform, pid FROM effective_snapshots WHERE build_id = ANY($1) AND name = ANY($2)",
            [build_ids.into(), names.into()],
        ))
        .await?
        .into_iter()
        .filter_map(|r| {
            let key = (r.try_get("", "build_id").ok()?, r.try_get("", "name").ok()?, r.try_get("", "platform").ok()?);
            Some((key, r.try_get::<Uuid>("", "pid").ok()?))
        })
        .collect();
    Ok(threads
        .iter()
        .map(|t| {
            let list: Vec<serde_json::Value> = all
                .iter()
                .filter(|c| c.thread_id == t.id)
                .map(|c| {
                    let person = c.user_id.and_then(|id| people.get(&id)).map(|u| u.name.clone());
                    serde_json::json!({
                        "id": c.pid, "author": { "kind": c.author_kind, "name": person, "agent": c.agent },
                        "body": c.body, "created_at": c.created_at.to_rfc3339(), "updated_at": c.updated_at.to_rfc3339(),
                    })
                })
                .collect();
            serde_json::json!({
                "id": t.pid, "snapshot": t.snapshot_name, "platform": t.platform, "page": t.page, "side": t.side,
                "anchor": t.anchor, "started_in_build": t.build_id.and_then(|id| build_numbers.get(&id)),
                "started_in_snapshot": t.build_id.and_then(|id| drawn_on.get(&(id, t.snapshot_name.clone(), t.platform.clone()))),
                "resolved": t.resolved_at.is_some(), "resolved_at": t.resolved_at.map(|d| d.to_rfc3339()),
                "comments": list,
            })
        })
        .collect())
}

/// The project's branches with open threads, and how many each: for `whoami` and `get_build`.
///
/// # Errors
/// On a database error.
pub async fn open_by_branch(db: &impl ConnectionTrait, project_id: i64) -> ModelResult<Vec<(String, i64)>> {
    use sea_orm::{DbBackend, Statement};
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT branch, COUNT(*)::BIGINT AS open FROM comment_threads WHERE project_id = $1 AND resolved_at IS NULL \
             GROUP BY branch ORDER BY branch",
            [project_id.into()],
        ))
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| Some((r.try_get::<String>("", "branch").ok()?, r.try_get::<i64>("", "open").ok()?)))
        .collect())
}

#[cfg(test)]
mod wrote_tests {
    use super::*;

    fn comment(user_id: Option<i64>, kind: &str) -> comments::Model {
        comments::Model {
            id: 1,
            pid: Uuid::new_v4(),
            thread_id: 1,
            user_id,
            author_kind: kind.into(),
            agent: None,
            body: "x".into(),
            created_at: chrono::Utc::now().into(),
            updated_at: chrono::Utc::now().into(),
        }
    }

    #[test]
    fn a_person_s_comment_stays_theirs_even_once_their_account_is_gone() {
        let token = Author { user_id: None, agent: Some("ci".into()) };
        let me = Author { user_id: Some(7), agent: None };
        assert!(wrote(&comment(Some(7), "person"), &me));
        assert!(!wrote(&comment(Some(8), "person"), &me));
        assert!(wrote(&comment(None, "agent"), &token), "a project token's agent's comment");
        assert!(!wrote(&comment(None, "person"), &token), "a deleted person's comment isn't a token's");
        assert!(!wrote(&comment(None, "agent"), &me));
    }
}
