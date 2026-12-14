//! Comment threads in the web app: a person's new thread or reply on a snapshot, editing and deleting their own
//! comments (admins: anyone's), and resolving or reopening a thread.

use axum::response::Response;
use laravel::auth::Auth;
use laravel::prelude::*;

use crate::http::api::Body;
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::json;

use super::{UiError, member_project, need, required, respond};
use crate::auth::Role;
use crate::domain::comments::{self, Anchor, Author, Place};
use crate::models::{Build, User};

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}/comments", post_comment);
    route.patch("/api/ui/orgs/{org}/projects/{project}/comments/{id}", edit_comment);
    route.delete("/api/ui/orgs/{org}/projects/{project}/comments/{id}", delete_comment);
    route.post("/api/ui/orgs/{org}/projects/{project}/threads/{id}/resolve", resolve_thread);
}

#[derive(Deserialize)]
pub struct CommentParams {
    /// Reply in this thread; otherwise start one on the snapshot.
    thread: Option<Uuid>,
    page: Option<i32>,
    side: Option<String>,
    anchor: Option<Anchor>,
    body: String,
}

/// `POST …/snapshots/{pid}/comments` (members, not read-only: a thread blocks approving its snapshot, and a reply
/// reopens a resolved one). Answers the snapshot's threads.
pub async fn post_comment(
    auth: Auth<User>,
    Params((org, project, number, pid)): Params<(String, String, i32, Uuid)>,
    Body(p): Body<CommentParams>,
) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, role) = member_project(&user, &org, &project).await?;
            need(role, Role::Member, "comment")?;
            let build = Build::query()
                .filter(Build::project_id.eq(project.id) & Build::number.eq(number))
                .first()
                .await?
                .ok_or_else(UiError::not_found)?;
            let snapshot = crate::domain::snapshots::in_build(build.id, pid).await?.ok_or_else(UiError::not_found)?;
            let author = Author { user_id: Some(user.id), by_agent: false, agent: None };
            match p.thread {
                Some(thread) => {
                    let t = comments::thread(project.id, thread).await?.ok_or_else(UiError::not_found)?;
                    comments::reply(t, &author, &p.body).await?.map_err(UiError::bad_request)?;
                }
                None => {
                    let place = Place {
                        page: p.page,
                        side: p.side.unwrap_or_else(|| "head".into()),
                        anchor: p.anchor.unwrap_or(Anchor::Image),
                    };
                    comments::start(&build, &snapshot, &place, &author, &p.body)
                        .await?
                        .map_err(UiError::bad_request)?;
                }
            }
            let threads = comments::list(
                project.id,
                &build.branch,
                Some((snapshot.name.as_str(), snapshot.platform.as_str())),
                true,
            )
            .await?;
            Ok(json!({ "threads": threads }))
        }
        .await,
    )
}

#[derive(Deserialize)]
pub struct EditCommentParams {
    body: String,
}

/// `PATCH …/comments/{id}`: edit your own comment.
pub async fn edit_comment(
    auth: Auth<User>,
    Params((org, project, id)): Params<(String, String, Uuid)>,
    Body(p): Body<EditCommentParams>,
) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, _) = member_project(&user, &org, &project).await?;
            let (c, _) = comments::comment(project.id, id).await?.ok_or_else(UiError::not_found)?;
            let c = comments::edit(c, &Author { user_id: Some(user.id), by_agent: false, agent: None }, &p.body)
                .await?
                .map_err(UiError::bad_request)?;
            Ok(json!({ "id": c.pid, "body": c.body }))
        }
        .await,
    )
}

/// `DELETE …/comments/{id}`: delete your own comment (admins: anyone's).
pub async fn delete_comment(auth: Auth<User>, Params((org, project, id)): Params<(String, String, Uuid)>) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, role) = member_project(&user, &org, &project).await?;
            let (c, _) = comments::comment(project.id, id).await?.ok_or_else(UiError::not_found)?;
            let gone = comments::delete(
                c,
                &Author { user_id: Some(user.id), by_agent: false, agent: None },
                role == Role::Admin,
            )
            .await?
            .map_err(UiError::bad_request)?;
            Ok(json!({ "thread_deleted": gone }))
        }
        .await,
    )
}

#[derive(Deserialize)]
pub struct ResolveParams {
    resolved: bool,
}

/// `POST …/threads/{id}/resolve` (members, not read-only): resolve a thread, or reopen it.
pub async fn resolve_thread(
    auth: Auth<User>,
    Params((org, project, id)): Params<(String, String, Uuid)>,
    Body(p): Body<ResolveParams>,
) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, role) = member_project(&user, &org, &project).await?;
            need(role, Role::Member, "resolve comment threads")?;
            let t = comments::thread(project.id, id).await?.ok_or_else(UiError::not_found)?;
            let t = comments::resolve(t, p.resolved, Some(user.id), None).await?;
            Ok(json!({ "id": t.pid, "resolved": t.resolved_at.is_some() }))
        }
        .await,
    )
}
