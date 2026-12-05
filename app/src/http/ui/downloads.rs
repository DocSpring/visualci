//! A build's images as one tar.zst from the build page (sc-8869): the same downloads as the API's
//! (`domain::downloads`), for any member of the project's organization, read-only ones included. `POST
//! …/builds/{number}/downloads` with a filter returns the download, building or ready; `GET …/downloads/{pid}` polls
//! it. A ready one has a `url` (an hour) to the archive.

use axum::response::Response;
use laravel::auth::Auth;
use laravel::prelude::*;
use laravel::str::Uuid;

use super::{UiError, member_project, required, respond};
use crate::domain::downloads::{self, Filter, Refused};
use crate::http::api::Body;
use crate::jobs::build_download::BuildDownload;
use crate::models::{Build, Download, User};
use crate::storage::BlobStore;

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs/{org}/projects/{project}/builds/{number}/downloads", request);
    route.get("/api/ui/orgs/{org}/projects/{project}/downloads/{pid}", show);
}

/// `POST …/builds/{number}/downloads`.
pub async fn request(
    auth: Auth<User>,
    Params((org, project, number)): Params<(String, String, i32)>,
    Body(filter): Body<Filter>,
) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, _) = member_project(&user, &org, &project).await?;
            let build = Build::query()
                .filter(Build::project_id.eq(project.id) & Build::number.eq(number))
                .first()
                .await?
                .ok_or_else(UiError::not_found)?;
            let (mut download, new) = downloads::request(&build, &filter).await?.map_err(|r| match r {
                Refused::Invalid(m) => UiError::bad_request(m),
                Refused::Busy(m) => UiError::too_many_requests(m),
            })?;
            if new {
                BuildDownload { download_id: download.id }.dispatch().await?;
                // A job that runs inline (or quickly) has already finished it.
                download = Download::find_or_fail(download.id).await?;
            }
            Ok(downloads::to_json(&download, &BlobStore::current().await?))
        }
        .await,
    )
}

/// `GET …/downloads/{pid}`.
pub async fn show(auth: Auth<User>, Params((org, project, pid)): Params<(String, String, Uuid)>) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, _) = member_project(&user, &org, &project).await?;
            let download =
                Download::query().filter(Download::pid.eq(pid)).first().await?.ok_or_else(UiError::not_found)?;
            let build = Build::find_or_fail(download.build_id).await?;
            if build.project_id != project.id {
                return Err(UiError::not_found());
            }
            Ok(downloads::to_json(&download, &BlobStore::current().await?))
        }
        .await,
    )
}
