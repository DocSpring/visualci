//! Bulk downloads of a build's images (sc-8869): `POST /api/v1/builds/{id or number}/downloads` with a filter
//! (`state`, `sides`, `glob`) returns the download, building or ready; `GET /api/v1/downloads/{id}` polls it. A ready
//! one has a `url` (an hour) to the tar.zst. Free.

use axum::response::Response;
use laravel::prelude::*;
use laravel::str::Uuid;

use super::{ApiError, ApiProject, Body};
use crate::domain::downloads::{self, Filter, Refused};
use crate::jobs::build_download::BuildDownload;
use crate::models::{Build, Download, Project};
use crate::storage::BlobStore;

pub fn routes(route: &mut Router) {
    route.post("/v1/builds/{build}/downloads", request);
    route.get("/v1/downloads/{pid}", show);
}

fn respond(result: Result<serde_json::Value, ApiError>) -> Response {
    match result {
        Ok(body) => axum::response::IntoResponse::into_response(axum::Json(body)),
        Err(e) => axum::response::IntoResponse::into_response(e),
    }
}

/// The project's build with this id, or this number (`12` or `#12`).
async fn find_build(project: &Project, build: &str) -> Result<Build, ApiError> {
    let query = Build::query().filter(Build::project_id.eq(project.id));
    let found = match build.parse::<Uuid>() {
        Ok(pid) => query.filter(Build::pid.eq(pid)).first().await?,
        Err(_) => {
            let number: i32 = build.trim_start_matches('#').parse().map_err(|_| ApiError::not_found())?;
            query.filter(Build::number.eq(number)).first().await?
        }
    };
    found.ok_or_else(ApiError::not_found)
}

/// `POST /api/v1/builds/{id or number}/downloads`.
pub async fn request(
    auth: Result<ApiProject, ApiError>,
    Params(build): Params<String>,
    Body(filter): Body<Filter>,
) -> Response {
    respond(
        async {
            let ApiProject { project, .. } = auth?;
            let build = find_build(&project, &build).await?;
            let (mut download, new) = downloads::request(&build, &filter).await?.map_err(|r| match r {
                Refused::Invalid(m) => ApiError::bad_request(m),
                Refused::Busy(m) => ApiError::too_many_requests(m),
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

/// `GET /api/v1/downloads/{id}`.
pub async fn show(auth: Result<ApiProject, ApiError>, Params(pid): Params<Uuid>) -> Response {
    respond(
        async {
            let ApiProject { project, .. } = auth?;
            let download =
                Download::query().filter(Download::pid.eq(pid)).first().await?.ok_or_else(ApiError::not_found)?;
            let build = Build::find_or_fail(download.build_id).await?;
            if build.project_id != project.id {
                return Err(ApiError::not_found());
            }
            Ok(downloads::to_json(&download, &BlobStore::current().await?))
        }
        .await,
    )
}
