//! `GET /api/v1/builds/{pid}/snapshots`: a build's snapshots, for the CLI's checks.

use axum::response::Response;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};

use super::builds::{own_build, respond};
use super::{ApiError, ApiProject, ApiUpload};

#[derive(Debug, Default, Deserialize)]
pub struct SnapshotFilter {
    /// A state, or `changes` for changed, added and removed.
    state: Option<String>,
}

#[derive(Debug, Serialize)]
struct SnapshotSummary {
    id: Uuid,
    name: String,
    platform: String,
    kind: String,
    state: String,
    review: Option<String>,
    error: Option<String>,
}

/// `GET /api/v1/builds/{pid}/snapshots?state=`: every snapshot of the build, its own and those it reads from earlier
/// builds.
pub async fn list_snapshots(
    auth: Result<ApiUpload, ApiError>,
    Params(pid): Params<Uuid>,
    filter: axum::extract::Query<SnapshotFilter>,
) -> Response {
    respond(
        async {
            let ApiUpload(ApiProject { project, upload_build, .. }) = auth?;
            let build = own_build(&project, upload_build, pid).await?;
            let state = filter.0.state;
            let list: Vec<SnapshotSummary> = crate::domain::snapshots::of_build(build.id)
                .await?
                .into_iter()
                .filter(|s| {
                    state
                        .as_deref()
                        .is_none_or(|st| st == s.state || (st == "changes" && crate::domain::snapshots::is_change(s)))
                })
                .map(|s| SnapshotSummary {
                    id: s.pid,
                    name: s.name,
                    platform: s.platform,
                    kind: s.kind,
                    state: s.state,
                    review: s.review,
                    error: s.error,
                })
                .collect();
            Ok(serde_json::json!({ "snapshots": list }))
        }
        .await,
    )
}
