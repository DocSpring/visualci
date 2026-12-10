//! `POST /api/v1/builds/{pid}/retry`: compare a completed build's failed snapshots again ([`domain::retries`]).

use axum::response::Response;
use laravel::prelude::*;
use laravel::str::Uuid;

use super::builds::{BuildResponse, own_build, respond};
use super::{ApiError, ApiProject};
use crate::auth::{Principal, Via};
use crate::domain::approvers::{self, Actor};
use crate::domain::{boxed, retries};

pub fn routes(route: &mut Router) {
    route.post("/v1/builds/{pid}/retry", retry);
}

/// Retry a build's failed snapshots. Who may: the project's token, or a person who may review the project (a member,
/// not read-only, allowed by its approver rules). A build that can't be retried is a 409 saying why. The response is
/// the build, processing again.
pub async fn retry(auth: Result<ApiProject, ApiError>, Params(pid): Params<Uuid>) -> Response {
    respond(
        async {
            let ApiProject { project, organization, principal, .. } = auth?;
            let actor = match &principal {
                Principal::Project { .. } => Actor::ProjectToken,
                Principal::User { user, via: Via::Admin { .. } } if user.staff => Actor::Staff,
                Principal::User { user, .. } => {
                    // `ApiProject` let in members, never read-only ones.
                    let role = principal.role_in(&project).await?.ok_or_else(ApiError::not_found)?;
                    Actor::Person { user_id: user.id, role }
                }
            };
            if let Err(why) = approvers::may_review(&project, actor, "retry").await? {
                return Err(ApiError::forbidden(why));
            }
            let build = own_build(&project, None, pid).await?;
            let build = boxed(|| retries::retry_failed(&build, &project)).await?.map_err(ApiError::conflict)?;
            Ok(BuildResponse::new(&build, &project, &organization)
                .with_blocked(&build, &project, &organization)
                .await?)
        }
        .await,
    )
}
