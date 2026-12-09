//! The project's also accepted versions and ignored changes, for its settings, and removing one to undo it
//! (sc-11441, `domain::page_exceptions`).

use axum::response::Response;
use laravel::auth::Auth;
use laravel::prelude::*;
use laravel::str::Uuid;

use super::builds::may_review;
use super::{UiError, member_project, need, required, respond};
use crate::auth::Role;
use crate::domain::page_exceptions::{self, Kind};
use crate::models::{Snapshot, User};
use crate::storage::BlobStore;

pub fn routes(route: &mut Router) {
    route.get("/api/ui/orgs/{org}/projects/{project}/page-exceptions", list);
    route.delete("/api/ui/orgs/{org}/projects/{project}/page-exceptions/{kind}/{id}", remove);
    route.delete(
        "/api/ui/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}/pages/{position}/{action}",
        undo_page_action,
    );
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
/// compare the page as if it had never been accepted or ignored.
pub async fn remove(
    auth: Auth<User>,
    Params((org, project, kind, id)): Params<(String, String, String, i64)>,
) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, role) = member_project(&user, &org, &project).await?;
            let kind = Kind::parse(&kind).ok_or_else(UiError::not_found)?;
            need(role, Role::Member, "review builds")?;
            may_review(&project, &user, role, kind.action()).await?;
            if !page_exceptions::remove(project.id, kind, id).await? {
                return Err(UiError::not_found());
            }
            Ok(serde_json::json!({ "removed": id }))
        }
        .await,
    )
}

/// `DELETE …/builds/{number}/snapshots/{pid}/pages/{position}/{variant|ignore}` (whoever may take that action): the
/// toast's Undo. Removes what the action added and puts the page back to changed (`domain::page_undo`).
pub async fn undo_page_action(
    auth: Auth<User>,
    Params((org, project, number, pid, position, action)): Params<(String, String, i32, Uuid, i32, String)>,
) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, role) = member_project(&user, &org, &project).await?;
            let kind = Kind::parse(&action).ok_or_else(UiError::not_found)?;
            need(role, Role::Member, "review builds")?;
            may_review(&project, &user, role, kind.action()).await?;
            let build = super::builds::build_by_number(&project, number).await?;
            let snapshot = Snapshot::query()
                .filter(Snapshot::pid.eq(pid) & Snapshot::build_id.eq(build.id))
                .first()
                .await?
                .ok_or_else(UiError::not_found)?;
            let build = crate::domain::page_undo::undo(snapshot, build, project.id, position, &action)
                .await?
                .map_err(UiError::bad_request)?;
            crate::events::BuildChanged { build_id: build.id }.dispatch().await?;
            Ok(super::projects::build_summary(&build, true))
        }
        .await,
    )
}
