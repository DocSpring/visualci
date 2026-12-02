//! A compare request (queued) and a build's live status (server-sent events).

use laravel::http::sse::EventStream;
use laravel::prelude::*;
use laravel::task;
use serde_json::json;

use crate::jobs::CompareSnapshot;
use crate::models::{Build, Snapshot};

#[laravel::input]
#[validate(authenticated)]
pub struct CompareInput {
    base: String,
    head: String,
}

/// `POST /api/v1/snapshots/{id}/compare`: queue the comparison.
pub async fn compare(Params(id): Params<i64>, input: Valid<CompareInput>) -> laravel::Result<Json<serde_json::Value>> {
    let snapshot = Snapshot::find(id).await?.or_abort(404)?;
    let input = input.into_inner();
    CompareSnapshot { snapshot, base: input.base, head: input.head }.dispatch().await?;
    Ok(Json(json!({ "queued": true })))
}

/// `GET /api/v1/builds/{id}/events`: the build's state and snapshot counts each second, until it completes.
pub async fn events(Params(id): Params<i64>) -> EventStream {
    EventStream::channel(async move |sender| {
        loop {
            let Some(build) = Build::find(id).await? else { break };
            let pending = Snapshot::query()
                .filter(Snapshot::build_id.eq(id) & Snapshot::state.eq("pending"))
                .count()
                .await?;
            sender.send(Json(json!({ "state": build.state, "pending": pending }))).await?;
            if build.state == "completed" || build.state == "failed" {
                break;
            }
            task::sleep(1.seconds()).await;
        }
        Ok(())
    })
}
