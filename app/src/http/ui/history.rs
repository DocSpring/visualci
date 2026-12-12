//! A snapshot's history page (sc-12364): the builds that added, changed or removed it, with who decided each and its
//! image then ([`domain::snapshot_history`]).

use axum::response::Response;
use laravel::auth::Auth;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::json;

use super::builds::build_by_number;
use super::{UiError, respond, signed_in, viewer_project};
use crate::domain::{self, snapshots as snaps};
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.get("/api/ui/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}/history", show_history);
}

/// `GET …/builds/{number}/snapshots/{pid}/history`: the snapshot's steps across its suite's CI builds, newest first.
pub async fn show_history(
    auth: Auth<User>,
    Params((org, project, number, pid)): Params<(String, String, i32, Uuid)>,
) -> Response {
    respond(
        async {
            let user = signed_in(&auth).await?;
            let viewer = viewer_project(user.as_ref(), &org, &project).await?;
            let build = build_by_number(&viewer.project, number).await?;
            let snapshot = snaps::in_build(build.id, pid).await?.ok_or_else(UiError::not_found)?;
            let (steps, more) = domain::snapshot_history::of(&snapshot, &build).await?;
            Ok(json!({
                "build_number": build.number,
                "snapshot": { "id": snapshot.pid, "name": snapshot.name, "platform": snapshot.platform, "kind": snapshot.kind },
                "steps": steps,
                "more": more,
            }))
        }
        .await,
    )
}
