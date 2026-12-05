//! Gallery versions (sc-9563): `POST /api/v1/versions` records what the project's gallery published at a commit as a
//! release (`visualci release`), and `GET /api/v1/versions` lists them. See `domain::gallery_versions`.

use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

use super::{ApiError, ApiProject, Body};
use crate::domain::gallery_versions::{self as versions, Refused};

pub fn routes(route: &mut Router) {
    route.post("/v1/versions", record);
    route.get("/v1/versions", list);
}

#[derive(Debug, Deserialize)]
pub struct RecordParams {
    /// The version, as the project names it: `v2.0.0`.
    pub version: String,
    /// The commit it was released at.
    pub commit: String,
    /// Its ancestor commits, nearest first, for finding what the gallery published there.
    #[serde(default)]
    pub parent_commits: Vec<String>,
}

fn body(v: &versions::Version, org: &str, project: &str) -> serde_json::Value {
    let app_url = super::builds::app_url();
    json!({
        "key": v.key, "label": v.label, "commit": v.commit_sha, "released_at": v.released_at,
        "manifest": crate::domain::gallery::manifest_url(&app_url, org, &format!("{project}@{}", v.key)),
    })
}

/// `POST /api/v1/versions`: 201 when recorded, 200 when the same version was already recorded at that commit, 409
/// when it was recorded at another, 422 when the gallery published nothing at that commit.
pub async fn record(auth: Result<ApiProject, ApiError>, Body(params): Body<RecordParams>) -> axum::response::Response {
    let result = async {
        let ApiProject { project, organization, .. } = auth?;
        let commits = std::iter::once(&params.commit).chain(params.parent_commits.iter());
        if params.parent_commits.len() > 1000 || commits.clone().any(|c| !crate::domain::builds::id_like(c)) {
            return Err(ApiError::bad_request("commit and parent_commits must be commit SHAs, at most 1,000 parents"));
        }
        let history: Vec<String> = commits.cloned().collect();
        match versions::record(&project, &params.version, &history).await? {
            Ok((v, created)) => Ok((created, body(&v, &organization.slug, &project.slug))),
            Err(Refused::Invalid(m)) => Err(ApiError::bad_request(m)),
            Err(Refused::Taken(m)) => Err(ApiError::conflict(m)),
            Err(Refused::Nothing(m) | Refused::Full(m)) => Err(ApiError::unprocessable(m)),
        }
    }
    .await;
    match result {
        Ok((created, body)) => {
            let status = if created { axum::http::StatusCode::CREATED } else { axum::http::StatusCode::OK };
            axum::response::IntoResponse::into_response((status, axum::Json(body)))
        }
        Err(e) => axum::response::IntoResponse::into_response(e),
    }
}

/// `GET /api/v1/versions`: the project's versions, newest first.
pub async fn list(auth: Result<ApiProject, ApiError>) -> axum::response::Response {
    let result = async {
        let ApiProject { project, organization, .. } = auth?;
        let all = versions::list(project.id).await?;
        Ok::<_, ApiError>(json!({
            "versions": all.iter().map(|v| body(v, &organization.slug, &project.slug)).collect::<Vec<_>>(),
        }))
    }
    .await;
    match result {
        Ok(b) => axum::response::IntoResponse::into_response(axum::Json(b)),
        Err(e) => axum::response::IntoResponse::into_response(e),
    }
}
