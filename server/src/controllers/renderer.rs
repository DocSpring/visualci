//! The renderer API (`/internal/renderer`). Renderers run in a sandbox with no database access: they claim a
//! render here, download the PDF from a presigned URL, upload page images to presigned URLs and report the pages.
//! Authenticated with the shared renderer token.

use axum::http::request::Parts;
use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};
use serde::{Deserialize, Serialize};

use crate::{
    blobstore::BlobStore,
    models::{blobs, renders},
    settings::Settings,
    workers::process_build::{ProcessBuildWorker, ProcessBuildWorkerArgs},
};

pub struct RendererAuth;

impl axum::extract::FromRequestParts<AppContext> for RendererAuth {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, ctx: &AppContext) -> Result<Self> {
        let settings = Settings::from_context(ctx)?;
        let given = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or_default();
        let expected = settings.renderer_token.as_bytes();
        let ok = !expected.is_empty()
            && given.len() == expected.len()
            && given.bytes().zip(expected).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
        if ok { Ok(Self) } else { Err(Error::Unauthorized("invalid renderer token".into())) }
    }
}

#[derive(Debug, Deserialize)]
struct ClaimParams {
    /// The renderer image's version; only renders keyed to it are handed out.
    renderer_version: String,
}

#[derive(Debug, Serialize)]
struct Job {
    id: i64,
    engine: String,
    dpi: u32,
    source_url: String,
    source_sha256: String,
}

#[debug_handler]
async fn claim(
    _auth: RendererAuth,
    State(ctx): State<AppContext>,
    Json(params): Json<ClaimParams>,
) -> Result<Response> {
    let store = BlobStore::from_context(&ctx)?;
    let Some(render) = renders::Model::claim(&ctx.db, &params.renderer_version).await? else {
        return format::json(serde_json::json!({ "job": null }));
    };
    let (engine, dpi) = render.engine_and_dpi();
    let job = Job {
        id: render.id,
        engine,
        dpi,
        source_url: store.download_url(&render.source_blob),
        source_sha256: render.source_blob.clone(),
    };
    format::json(serde_json::json!({ "job": job }))
}

#[derive(Debug, Deserialize)]
struct UploadFile {
    sha256: String,
    size: i64,
    content_type: String,
}

#[derive(Debug, Deserialize)]
struct UploadsParams {
    files: Vec<UploadFile>,
}

#[debug_handler]
async fn uploads(
    _auth: RendererAuth,
    State(ctx): State<AppContext>,
    Path(_id): Path<i64>,
    Json(params): Json<UploadsParams>,
) -> Result<Response> {
    let store = BlobStore::from_context(&ctx)?;
    let mut urls = serde_json::Map::new();
    for f in params.files.iter().take(5000) {
        let blob = blobs::Model::register(&ctx.db, &f.sha256, f.size, &f.content_type).await?;
        if !blob.is_uploaded() {
            urls.insert(f.sha256.clone(), store.upload_url(&f.sha256).into());
        }
    }
    format::json(serde_json::json!({ "upload_urls": urls }))
}

#[derive(Debug, Deserialize)]
struct CompleteParams {
    #[serde(default)]
    pages: Vec<renders::RenderPage>,
    error: Option<String>,
}

#[debug_handler]
async fn complete(
    _auth: RendererAuth,
    State(ctx): State<AppContext>,
    Path(id): Path<i64>,
    Json(params): Json<CompleteParams>,
) -> Result<Response> {
    let store = BlobStore::from_context(&ctx)?;
    let render = renders::Model::find_by_id(&ctx.db, id).await.map_err(|_| Error::NotFound)?;
    if render.state != "rendering" {
        return bad_request("render isn't being rendered");
    }
    let result = if let Some(error) = params.error {
        render.into_active_model().fail(&ctx.db, &error).await?
    } else if params.pages.is_empty() {
        render.into_active_model().fail(&ctx.db, "the renderer produced no pages").await?
    } else {
        let images: Vec<String> = params.pages.iter().map(|p| p.image.clone()).collect();
        let missing = blobs::Model::confirm_uploads(&ctx.db, &store, &images).await?;
        if missing.is_empty() {
            render.into_active_model().complete(&ctx.db, &params.pages).await?
        } else {
            render
                .into_active_model()
                .fail(&ctx.db, &format!("page images not uploaded: {}", missing.join(", ")))
                .await?
        }
    };
    // Wake every build waiting on this render: builds whose snapshots use it, and processing builds in projects that
    // have this PDF (a build waits for its base's PDF to be drawn again with its own renderer settings). Processing a
    // build that's still waiting does nothing.
    let rows = ctx
        .db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT DISTINCT b.id FROM builds b JOIN snapshots s ON s.build_id = b.id \
             WHERE s.render_id = $1 AND b.state = 'processing' \
             UNION \
             SELECT b.id FROM builds b WHERE b.state = 'processing' AND b.project_id IN \
               (SELECT b2.project_id FROM builds b2 JOIN snapshots s2 ON s2.build_id = b2.id \
                WHERE s2.source_fingerprint = $2 AND s2.kind = 'document')",
            [result.id.into(), result.source_fingerprint.clone().into()],
        ))
        .await?;
    for row in rows {
        let build_id: i64 = row.try_get("", "id")?;
        ProcessBuildWorker::perform_later(&ctx, ProcessBuildWorkerArgs { build_id }).await?;
    }
    format::json(serde_json::json!({ "state": result.state }))
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/internal/renderer")
        .add("/claim", post(claim))
        .add("/renders/{id}/uploads", post(uploads))
        .add("/renders/{id}/complete", post(complete))
}
