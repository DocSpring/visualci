//! The renderer API (`/internal/renderer`). Renderers run in a sandbox with no database access: they claim a
//! render here, download the PDF from a presigned URL, upload page images to presigned URLs and report the pages.
//! Authenticated with the shared renderer token; uploading a render's pages and completing it also need the token its
//! claim was given (`X-Render-Token`), so a renderer acts only on the render it claimed.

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
        if same_secret(bearer(parts), &settings.renderer_token) {
            Ok(Self)
        } else {
            Err(Error::Unauthorized("invalid renderer token".into()))
        }
    }
}

/// The metrics scraper, with its own token: a renderer (which runs untrusted PDFs) can't read metrics, and the
/// scraper can't claim renders.
pub struct MetricsAuth;

impl axum::extract::FromRequestParts<AppContext> for MetricsAuth {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, ctx: &AppContext) -> Result<Self> {
        let settings = Settings::from_context(ctx)?;
        if same_secret(bearer(parts), &settings.metrics_token) {
            Ok(Self)
        } else {
            Err(Error::Unauthorized("invalid metrics token".into()))
        }
    }
}

fn bearer(parts: &Parts) -> &str {
    parts
        .headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
}

/// A constant-time comparison; an empty expected secret matches nothing.
fn same_secret(given: &str, expected: &str) -> bool {
    let expected = expected.as_bytes();
    !expected.is_empty()
        && given.len() == expected.len()
        && given.bytes().zip(expected).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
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
    /// This claim's token: `X-Render-Token` on this render's uploads and completion.
    token: String,
}

/// The render `id`, when the request carries its current claim's token (`X-Render-Token`).
async fn claimed_render(ctx: &AppContext, headers: &axum::http::HeaderMap, id: i64) -> Result<renders::Model> {
    let token = headers.get("x-render-token").and_then(|v| v.to_str().ok()).unwrap_or_default();
    let render = renders::Model::find_by_id(&ctx.db, id).await.map_err(|_| Error::NotFound)?;
    if render.claimed_with(token) { Ok(render) } else { Err(Error::Unauthorized("not this render's claim".into())) }
}

#[debug_handler]
async fn claim(
    _auth: RendererAuth,
    State(ctx): State<AppContext>,
    Json(params): Json<ClaimParams>,
) -> Result<Response> {
    let store = BlobStore::from_context(&ctx)?;
    let Some((render, token)) = renders::Model::claim(&ctx.db, &params.renderer_version).await? else {
        return format::json(serde_json::json!({ "job": null }));
    };
    let (engine, dpi) = render.engine_and_dpi();
    let job = Job {
        id: render.id,
        engine,
        dpi,
        source_url: store.download_url(&render.source_blob),
        source_sha256: render.source_blob.clone(),
        token,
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
    Path(id): Path<i64>,
    headers: axum::http::HeaderMap,
    Json(params): Json<UploadsParams>,
) -> Result<Response> {
    claimed_render(&ctx, &headers, id).await?;
    let store = BlobStore::from_context(&ctx)?;
    let mut urls = serde_json::Map::new();
    for f in params.files.iter().take(5000) {
        // Page images only: a render uploads PNGs, never a type a browser would run.
        if f.content_type != "image/png" || f.size <= 0 || f.size > crate::blobstore::MAX_BLOB_BYTES as i64 {
            return Err(Error::BadRequest(format!("{}: page images are PNGs of at most 64 MiB", f.sha256)));
        }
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
    headers: axum::http::HeaderMap,
    Json(params): Json<CompleteParams>,
) -> Result<Response> {
    let store = BlobStore::from_context(&ctx)?;
    let render = claimed_render(&ctx, &headers, id).await?;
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

/// Prometheus metrics for the renderers, from the last 24 hours of renders: seconds per page and queue wait
/// (quantiles), renders finished by state, pages drawn, and what's queued or rendering now. For pricing and scaling.
/// Scraped with the renderer token.
async fn metrics(_auth: MetricsAuth, State(ctx): State<AppContext>) -> Result<Response> {
    let row = ctx
        .db
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "WITH recent AS (SELECT * FROM renders WHERE completed_at > now() - interval '24 hours'), \
                  done AS (SELECT render_ms / 1000.0 / GREATEST(jsonb_array_length(pages), 1) AS per_page, \
                                  jsonb_array_length(pages) AS pages, wait_ms / 1000.0 AS wait \
                           FROM recent WHERE state = 'done' AND render_ms IS NOT NULL) \
             SELECT \
               (SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY per_page) FROM done)::FLOAT8 AS page_p50, \
               (SELECT percentile_cont(0.9) WITHIN GROUP (ORDER BY per_page) FROM done)::FLOAT8 AS page_p90, \
               (SELECT percentile_cont(0.99) WITHIN GROUP (ORDER BY per_page) FROM done)::FLOAT8 AS page_p99, \
               (SELECT percentile_cont(0.5) WITHIN GROUP (ORDER BY wait) FROM done)::FLOAT8 AS wait_p50, \
               (SELECT percentile_cont(0.9) WITHIN GROUP (ORDER BY wait) FROM done)::FLOAT8 AS wait_p90, \
               (SELECT percentile_cont(0.99) WITHIN GROUP (ORDER BY wait) FROM done)::FLOAT8 AS wait_p99, \
               (SELECT COUNT(*) FROM done)::BIGINT AS done_count, \
               (SELECT COALESCE(SUM(per_page), 0) FROM done)::FLOAT8 AS page_sum, \
               (SELECT COALESCE(SUM(wait), 0) FROM done)::FLOAT8 AS wait_sum, \
               (SELECT COALESCE(SUM(pages), 0) FROM done)::BIGINT AS pages, \
               (SELECT COUNT(*) FROM recent WHERE state = 'failed')::BIGINT AS failed_count, \
               (SELECT COUNT(*) FROM renders WHERE state = 'queued')::BIGINT AS queued, \
               (SELECT COUNT(*) FROM renders WHERE state = 'rendering')::BIGINT AS rendering",
        ))
        .await?
        .ok_or_else(|| Error::string("no metrics row"))?;
    let f = |name: &str| row.try_get::<Option<f64>>("", name).ok().flatten();
    let n = |name: &str| row.try_get::<i64>("", name).unwrap_or(0);
    let mut out = String::new();
    // Quantiles appear once a render has finished in the window; _sum and _count always do. Every web pod reports the
    // same database's numbers, so dashboards take max across pods, not sum.
    let mut summary = |metric: &str, help: &str, values: [(&str, Option<f64>); 3], sum: f64, count: i64| {
        out.push_str(&format!("# HELP {metric} {help}\n# TYPE {metric} summary\n"));
        for (q, v) in values {
            if let Some(v) = v {
                out.push_str(&format!("{metric}{{quantile=\"{q}\"}} {v}\n"));
            }
        }
        out.push_str(&format!("{metric}_sum {sum}\n{metric}_count {count}\n"));
    };
    summary(
        "visualci_render_page_seconds",
        "Seconds from claim to completion per page drawn, renders finished in the last 24 hours.",
        [("0.5", f("page_p50")), ("0.9", f("page_p90")), ("0.99", f("page_p99"))],
        f("page_sum").unwrap_or(0.0),
        n("done_count"),
    );
    summary(
        "visualci_render_queue_wait_seconds",
        "Seconds a render waited in the queue before a renderer claimed it, renders finished in the last 24 hours.",
        [("0.5", f("wait_p50")), ("0.9", f("wait_p90")), ("0.99", f("wait_p99"))],
        f("wait_sum").unwrap_or(0.0),
        n("done_count"),
    );
    let gauge = |out: &mut String, metric: &str, help: &str, lines: &[(&str, i64)]| {
        out.push_str(&format!("# HELP {metric} {help}\n# TYPE {metric} gauge\n"));
        for (labels, v) in lines {
            out.push_str(&format!("{metric}{labels} {v}\n"));
        }
    };
    gauge(
        &mut out,
        "visualci_renders_finished_24h",
        "Renders finished in the last 24 hours, by state.",
        &[("{state=\"done\"}", n("done_count")), ("{state=\"failed\"}", n("failed_count"))],
    );
    gauge(&mut out, "visualci_render_pages_24h", "Pages drawn in the last 24 hours.", &[("", n("pages"))]);
    gauge(
        &mut out,
        "visualci_renders_now",
        "Renders queued or being drawn now.",
        &[("{state=\"queued\"}", n("queued")), ("{state=\"rendering\"}", n("rendering"))],
    );
    Ok(([(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")], out).into_response())
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/internal/renderer")
        .add("/metrics", get(metrics))
        .add("/claim", post(claim))
        .add("/renders/{id}/uploads", post(uploads))
        .add("/renders/{id}/complete", post(complete))
}
