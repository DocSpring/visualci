//! The renderer API (`/internal/renderer`). Renderers run in a sandbox with no database access: they claim a render
//! here, download the PDF from a presigned URL, upload page images to presigned URLs and report the pages.
//!
//! Every route checks its token itself, whatever the request's Host: the routes are reachable from any host the host
//! routing doesn't know (the cluster address the renderers use), and a client chooses its Host header. Claiming,
//! uploading and completing take the shared renderer token; uploading a render's pages and completing it also need the
//! token its claim was given (`X-Render-Token`), so a renderer acts only on the render it claimed. The metrics take the
//! scraper's own token: a renderer (which runs untrusted PDFs) can't read metrics, and the scraper can't claim renders.

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use laravel::db;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::Renderer;
use crate::domain::renders::{self, RenderPage};
use crate::models::Render;
use crate::storage::BlobStore;

pub fn routes(route: &mut Router) {
    route.prefix("/internal/renderer").group(|route| {
        route.get("/metrics", metrics);
        route.post("/claim", claim);
        route.post("/renders/{id}/uploads", uploads);
        route.post("/renders/{id}/complete", complete);
    });
}

fn error(status: StatusCode, kind: &str, description: impl Into<String>) -> Response {
    (status, axum::Json(json!({ "error": kind, "description": description.into() }))).into_response()
}

fn unauthorized(description: &str) -> Response {
    error(StatusCode::UNAUTHORIZED, "unauthorized", description)
}

fn server(e: &laravel::Error) -> Response {
    tracing::error!(error = %e, "renderer API request failed");
    error(StatusCode::INTERNAL_SERVER_ERROR, "internal_server_error", "Internal Server Error")
}

fn bearer(headers: &HeaderMap) -> &str {
    headers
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

/// `Err` with the 401 when the request doesn't carry the renderer token.
fn renderer_token(headers: &HeaderMap) -> Result<(), Response> {
    let settings = laravel::config();
    let config = settings.section::<Renderer>();
    if same_secret(bearer(headers), &config.token) { Ok(()) } else { Err(unauthorized("invalid renderer token")) }
}

/// The render `id`, when the request carries its current claim's token (`X-Render-Token`).
async fn claimed_render(headers: &HeaderMap, id: i64) -> Result<Render, Response> {
    let token = headers.get("x-render-token").and_then(|v| v.to_str().ok()).unwrap_or_default();
    let render = Render::find(id)
        .await
        .map_err(|e| server(&e))?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "not_found", "Resource was not found"))?;
    if renders::claimed_with(&render, token) { Ok(render) } else { Err(unauthorized("not this render's claim")) }
}

#[derive(Debug, Deserialize)]
pub struct ClaimParams {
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

/// `POST /internal/renderer/claim`: the next render to draw, or `{"job": null}`.
pub async fn claim(headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(r) = renderer_token(&headers) {
        return r;
    }
    let params: ClaimParams = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid body", e.to_string()),
    };
    let result = async {
        let store = BlobStore::current().await?;
        let Some((render, token)) = renders::claim(&params.renderer_version).await? else {
            return Ok(json!({ "job": null }));
        };
        let (engine, dpi) = renders::engine_and_dpi(&render);
        let job = Job {
            id: render.id,
            engine,
            dpi,
            source_url: store.download_url(&render.source_blob)?,
            source_sha256: render.source_blob.clone(),
            token,
        };
        Ok::<_, laravel::Error>(json!({ "job": job }))
    }
    .await;
    match result {
        Ok(body) => axum::Json(body).into_response(),
        Err(e) => server(&e),
    }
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

/// `POST /internal/renderer/renders/{id}/uploads`: upload URLs for a render's page images (PNGs only).
pub async fn uploads(Params(id): Params<i64>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(r) = renderer_token(&headers) {
        return r;
    }
    if let Err(r) = claimed_render(&headers, id).await {
        return r;
    }
    let params: UploadsParams = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid body", e.to_string()),
    };
    if params.files.len() > renders::MAX_UPLOADS {
        return error(
            StatusCode::BAD_REQUEST,
            "Bad Request",
            format!("{} files: a request names at most {}", params.files.len(), renders::MAX_UPLOADS),
        );
    }
    let max = i64::try_from(crate::storage::blobs::MAX_BLOB_BYTES).unwrap_or(i64::MAX);
    for f in &params.files {
        // Page images only: a render uploads PNGs, never a type a browser would run.
        if f.content_type != "image/png"
            || f.size <= 0
            || f.size > max
            || !crate::storage::blobs::valid_sha256(&f.sha256)
        {
            return error(
                StatusCode::BAD_REQUEST,
                "Bad Request",
                format!("{}: page images are PNGs of at most 64 MiB", f.sha256),
            );
        }
    }
    let result = async {
        let store = BlobStore::current().await?;
        let mut urls = serde_json::Map::new();
        let mut kinds = serde_json::Map::new();
        for f in &params.files {
            let blob = crate::domain::blobs::register(&f.sha256, f.size, &f.content_type).await?;
            if crate::domain::blobs::is_uploaded(&blob) {
                // Already stored (perhaps another tenant's): the renderer shows it drew the same PNG by uploading the
                // bytes to a key of this render's own, checked when it completes. The URL takes exactly the declared
                // size.
                let size = u64::try_from(f.size).unwrap_or_default();
                urls.insert(
                    f.sha256.clone(),
                    store.upload_url_for_key(&renders::proof_key(id, &f.sha256), size).into(),
                );
                kinds.insert(f.sha256.clone(), "proof".into());
            } else {
                urls.insert(f.sha256.clone(), store.upload_url(&f.sha256)?.into());
                kinds.insert(f.sha256.clone(), "blob".into());
            }
        }
        if let Err(m) = renders::record_uploads(id, &kinds).await? {
            return Ok(Err(m));
        }
        Ok::<_, laravel::Error>(Ok(json!({ "upload_urls": urls })))
    }
    .await;
    match result {
        Ok(Ok(body)) => axum::Json(body).into_response(),
        Ok(Err(m)) => error(StatusCode::BAD_REQUEST, "Bad Request", m),
        Err(e) => server(&e),
    }
}

/// Check that every page image is a PNG this render uploaded: a blob it uploaded (confirmed against its hash), or a
/// proof of one already stored (its bytes hash to it; the proof object is deleted). Returns what's wrong, if anything.
async fn check_images(store: &BlobStore, render: &Render, pages: &[RenderPage]) -> laravel::Result<Option<String>> {
    let kinds = render.uploads.as_object().cloned().unwrap_or_default();
    let mut blobs = Vec::new();
    let mut proofs = Vec::new();
    for p in pages {
        match kinds.get(&p.image).and_then(|k| k.as_str()) {
            Some("proof") => proofs.push(p.image.clone()),
            _ => blobs.push(p.image.clone()),
        }
    }
    blobs.sort();
    blobs.dedup();
    proofs.sort();
    proofs.dedup();
    let missing = crate::domain::blobs::confirm_uploads(store, &blobs).await?;
    if !missing.is_empty() {
        return Ok(Some(format!("page images not uploaded: {}", missing.join(", "))));
    }
    for sha in &proofs {
        let key = renders::proof_key(render.id, sha);
        let proven = store.verify_object(&key, sha).await?.is_some();
        store.delete_object(&key).await?;
        if !proven {
            return Ok(Some(format!("page image {sha} wasn't uploaded for this render")));
        }
    }
    let all: Vec<String> = blobs.iter().chain(&proofs).cloned().collect();
    for chunk in all.chunks(1000) {
        let wrong = crate::models::Blob::query()
            .filter(
                crate::models::Blob::sha256.is_in(chunk.to_vec()) & crate::models::Blob::content_type.ne("image/png"),
            )
            .first()
            .await?;
        if let Some(b) = wrong {
            return Ok(Some(format!("page image {} isn't a PNG", b.sha256)));
        }
    }
    Ok(None)
}

#[derive(Debug, Deserialize)]
struct CompleteParams {
    #[serde(default)]
    pages: Vec<RenderPage>,
    error: Option<String>,
    /// The PDF's fingerprint, as the renderer computed it from the file (sc-8999). Older renderers don't send it.
    #[serde(default)]
    document_fingerprint: Option<String>,
}

/// `POST /internal/renderer/renders/{id}/complete`: the render's pages (their images uploaded first), or its error.
/// Every build waiting on it is processed again.
pub async fn complete(Params(id): Params<i64>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(r) = renderer_token(&headers) {
        return r;
    }
    let render = match claimed_render(&headers, id).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let params: CompleteParams = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid body", e.to_string()),
    };
    let result = async {
        let store = BlobStore::current().await?;
        if params.error.is_none()
            && let Err(m) = renders::validate_pages(&render, &params.pages)
        {
            // A renderer that sends this has been taken over by its PDF, or is broken: the render fails.
            let failed = renders::fail(render, &m).await?;
            renders::wake_waiting(&failed).await?;
            return Ok(Err(m));
        }
        let result = if let Some(error) = params.error {
            renders::fail(render, &error).await?
        } else if params.pages.is_empty() {
            renders::fail(render, "the renderer produced no pages").await?
        } else if let Some(problem) = check_images(&store, &render, &params.pages).await? {
            renders::fail(render, &problem).await?
        } else {
            renders::complete(render, &params.pages, params.document_fingerprint.as_deref()).await?
        };
        renders::wake_waiting(&result).await?;
        Ok::<_, laravel::Error>(Ok(json!({ "state": result.state })))
    }
    .await;
    match result {
        Ok(Ok(body)) => axum::Json(body).into_response(),
        Ok(Err(m)) => error(StatusCode::BAD_REQUEST, "Bad Request", m),
        Err(e) => server(&e),
    }
}

/// `GET /internal/renderer/metrics`: Prometheus metrics for the renderers, from the last 24 hours of renders: seconds
/// per page and queue wait (quantiles), renders finished by state, pages drawn, and what's queued or rendering now.
/// Scraped with the metrics token.
pub async fn metrics(headers: HeaderMap) -> Response {
    let settings = laravel::config();
    let config = settings.section::<Renderer>();
    if !same_secret(bearer(&headers), &config.metrics_token) {
        return unauthorized("invalid metrics token");
    }
    match metrics_text().await {
        Ok(out) => ([(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")], out).into_response(),
        Err(e) => server(&e),
    }
}

async fn metrics_text() -> laravel::Result<String> {
    let row = db::query!(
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
           (SELECT COUNT(*) FROM renders WHERE state = 'rendering')::BIGINT AS rendering, \
           (SELECT COUNT(*) FROM gallery_purge_failures WHERE created_at > now() - interval '7 days')::BIGINT \
             AS gallery_purges_failed, \
           (SELECT COUNT(*) FROM failed_jobs WHERE failed_at > now() - interval '24 hours' \
             AND payload LIKE '%forge.check%')::BIGINT AS checks_failed, \
           (SELECT COUNT(*) FROM failed_jobs WHERE failed_at > now() - interval '24 hours' \
             AND payload LIKE '%forge.pr_comment%')::BIGINT AS comments_failed"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::Error::msg("no metrics row"))?;
    let f = |name: &str| row.try_get::<Option<f64>>(name).ok().flatten();
    let n = |name: &str| row.try_get::<i64>(name).unwrap_or(0);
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
    // Alerted on a rise (a warning: Cloudflare may serve a stale public-gallery screenshot until its cache expires).
    gauge(
        &mut out,
        "visualci_gallery_purges_failed_7d",
        "Public gallery purges that used up their retries in the last 7 days.",
        &[("", n("gallery_purges_failed"))],
    );
    // Alerted on any (critical: a pull request waits for a VisualCI check that never comes)
    gauge(
        &mut out,
        "visualci_forge_posts_failed_24h",
        "Forge checks and pull request comments refused until they used up their retries, in the last 24 hours.",
        &[("{kind=\"check\"}", n("checks_failed")), ("{kind=\"comment\"}", n("comments_failed"))],
    );
    gauge(
        &mut out,
        "visualci_renders_now",
        "Renders queued or being drawn now.",
        &[("{state=\"queued\"}", n("queued")), ("{state=\"rendering\"}", n("rendering"))],
    );
    // This pod's own count, unlike the database's numbers above: sum across pods. Alerted on (a warning) when one
    // tool's count rises by more than 3 in an hour: MCP calls are being stopped at their deadline.
    out.push_str(
        "# HELP visualci_mcp_tool_timeouts_total MCP tool calls stopped at their deadline, since this process \
         started.\n# TYPE visualci_mcp_tool_timeouts_total counter\n",
    );
    for (tool, n) in crate::mcp::tool_timeouts() {
        out.push_str(&format!("visualci_mcp_tool_timeouts_total{{tool=\"{tool}\"}} {n}\n"));
    }
    Ok(out)
}
