//! The project's also accepted versions and ignored changes, for its settings, and removing one to undo it
//! (sc-11441, `domain::page_exceptions`).

use axum::response::Response;
use laravel::auth::Auth;
use laravel::prelude::*;
use serde::Deserialize;

use crate::http::api::Body;

use super::builds::may_review;
use super::{UiError, member_project, need, required, respond};
use crate::auth::Role;
use crate::domain::page_exceptions::{self, Kind};
use crate::models::{Project, User};
use crate::storage::BlobStore;

pub fn routes(route: &mut Router) {
    route.get("/api/ui/orgs/{org}/projects/{project}/page-exceptions", list);
    route.delete("/api/ui/orgs/{org}/projects/{project}/page-exceptions/{kind}/{id}", remove);
    route.post("/api/ui/orgs/{org}/projects/{project}/page-exceptions/{kind}/restore", restore);
}

/// `GET …/page-exceptions` (members): `{variants, ignored}`, newest first.
pub async fn list(auth: Auth<User>, Params((org, project)): Params<(String, String)>) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, _) = member_project(&user, &org, &project).await?;
            let store = BlobStore::current().await?;
            Ok(page_exceptions::list(project.id, Some(&store)).await?)
        }
        .await,
    )
}

/// `DELETE …/page-exceptions/{variant|ignore}/{id}` (whoever may take that action in the project): later builds
/// compare the page as if it had never been accepted or ignored. `undo` is the removed row, sealed, for `restore`.
pub async fn remove(
    auth: Auth<User>,
    Params((org, project, kind, id)): Params<(String, String, String, i64)>,
) -> Response {
    respond(
        async {
            let (project, kind) = allowed(&auth, &org, &project, &kind).await?;
            let Some(undo) = page_exceptions::remove(project.id, kind, id).await? else {
                return Err(UiError::not_found());
            };
            Ok(serde_json::json!({ "removed": id, "undo": undo }))
        }
        .await,
    )
}

/// The project and kind, when the signed-in person may take that kind's action there: removing and putting back need
/// the same permission as adding.
async fn allowed(auth: &Auth<User>, org: &str, project: &str, kind: &str) -> super::Result<(Project, Kind)> {
    let user = required(auth).await?;
    let (_, project, role) = member_project(&user, org, project).await?;
    let kind = Kind::parse(kind).ok_or_else(UiError::not_found)?;
    need(role, Role::Member, "review builds")?;
    may_review(&project, &user, role, kind.action()).await?;
    Ok((project, kind))
}

#[derive(Deserialize)]
pub struct RestoreParams {
    undo: String,
}

/// `POST …/page-exceptions/{variant|ignore}/restore` `{undo}` (whoever may take that action): the toast's Undo after
/// Remove puts the row back as it was (sc-11457).
pub async fn restore(
    auth: Auth<User>,
    Params((org, project, kind)): Params<(String, String, String)>,
    Body(p): Body<RestoreParams>,
) -> Response {
    respond(
        async {
            let (project, kind) = allowed(&auth, &org, &project, &kind).await?;
            match page_exceptions::restore(project.id, kind, &p.undo).await? {
                Ok(id) => Ok(serde_json::json!({ "restored": id })),
                Err(message) => Err(UiError::bad_request(message)),
            }
        }
        .await,
    )
}
