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
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::Renderer;
use crate::domain::renders::{self, RenderPage};
use crate::models::Render;
use crate::storage::BlobStore;

#[path = "renderer_metrics.rs"]
mod metrics;
use metrics::metrics;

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
    /// The renderer reads pages' layouts: it may claim a render whose key has `+text` (an older one never does).
    #[serde(default)]
    text_layout: bool,
    /// The renderer converts Office documents to PDF (sc-12360): it may claim one (an older one never does).
    #[serde(default)]
    office: bool,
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
    /// Also read each page's text with its position (the render's key has `+text`).
    text_layout: bool,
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
        let Some((render, token)) = renders::claim(&params.renderer_version, params.text_layout, params.office).await?
        else {
            return Ok(json!({ "job": null }));
        };
        let (engine, dpi) = renders::engine_and_dpi(&render);
        let text_layout = crate::domain::projects::has_text_layout(&render.renderer);
        let job = Job {
            id: render.id,
            engine,
            dpi,
            source_url: store.download_url(&render.source_blob)?,
            source_sha256: render.source_blob.clone(),
            token,
            text_layout,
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
    let claim = match claimed_render(&headers, id).await {
        Ok(render) => render.claim_token_hash.unwrap_or_default(),
        Err(r) => return r,
    };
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
                // bytes to a key of this claim's own, checked when it completes. The URL takes the declared size.
                let size = u64::try_from(f.size).unwrap_or_default();
                urls.insert(
                    f.sha256.clone(),
                    store.upload_url_for_key(&renders::proof_key(id, &claim, &f.sha256), size).into(),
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

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CompleteParams {
    pages: Vec<RenderPage>,
    error: Option<String>,
    /// The PDF's fingerprint, as the renderer computed it from the file (sc-8999). Older renderers don't send it.
    document_fingerprint: Option<String>,
    /// With `error`: the renderer found the PDF itself can't be read or drawn, so another attempt would fail the same
    /// way (sc-10019). The render isn't drawn again.
    permanent: bool,
    /// With `pages`: what the renderer drew differently from the PDF as written (sc-10019).
    warnings: Vec<String>,
    /// The PDF is encrypted and the renderer can't open it without its password (a user password, or certificate
    /// encryption): no pages, a warning saying so, and the render is done (sc-10424). Its snapshot is compared by the
    /// file's fingerprint. Without it, a report with no pages is a failure.
    encrypted: bool,
    /// The PDF's page tree has no pages (a test suite can make one): no pages, a warning saying so, and the render is
    /// done. It compares as a PDF with none: a change from a base with pages, unchanged beside another empty one.
    empty: bool,
    /// With `encrypted`: the PDF's structure, when its fingerprint is made of it (sc-10569). Kept so the snapshot page
    /// can say what changed; one that doesn't parse is left out.
    structure: Option<serde_json::Value>,
}

/// `POST /internal/renderer/renders/{id}/complete`: the render's pages (their images uploaded first), or its error.
///
/// Answers at once whatever the page count: the pages are checked for shape here ([`renders::validate_pages`]) and kept
/// with the render, which moves to `verifying`; a job checks the page images in the blob store and finishes it
/// ([`renders::finish`]), and the builds waiting on it are processed again then. An error, or no pages from a PDF
/// that isn't encrypted or empty, fails the render here. Sending a report again with the same claim's token after it went through (its answer lost) changes nothing
/// and answers the render's state.
pub async fn complete(Params(id): Params<i64>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Err(r) = renderer_token(&headers) {
        return r;
    }
    let token = headers.get("x-render-token").and_then(|v| v.to_str().ok()).unwrap_or_default();
    let render = match Render::find(id).await {
        Ok(Some(r)) => r,
        Ok(None) => return error(StatusCode::NOT_FOUND, "not_found", "Resource was not found"),
        Err(e) => return server(&e),
    };
    if !renders::claimed_with(&render, token) {
        if renders::reported_with(&render, token) {
            return axum::Json(json!({ "state": render.state })).into_response();
        }
        return unauthorized("not this render's claim");
    }
    let params: CompleteParams = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid body", e.to_string()),
    };
    // Every write below holds only while this claim does: a report racing a new claim (the sweep requeued the render
    // and another renderer took it) changes nothing.
    let hash = render.claim_token_hash.clone().unwrap_or_default();
    let guard = renders::Guard::Claim(&hash);
    let result = async {
        if params.error.is_none()
            && let Err(m) = renders::validate_pages(&render, &params.pages)
        {
            // A renderer that sends this has been taken over by its PDF, or is broken: the render fails.
            let Some(failed) = renders::fail(&render, guard, &m).await? else { return Ok(Lost) };
            renders::wake_waiting(&failed).await?;
            return Ok(Refused(m));
        }
        let state = if params.error.is_some() || (params.pages.is_empty() && !params.encrypted && !params.empty) {
            let error = params.error.as_deref().unwrap_or("the renderer produced no pages");
            // A PDF that can't be read fails the same way every time: its attempts are used up (sc-10019).
            let failed = if params.permanent && params.error.is_some() {
                renders::fail_permanently(&render, guard, error).await?
            } else {
                renders::fail(&render, guard, error).await?
            };
            let Some(failed) = failed else { return Ok(Lost) };
            renders::wake_waiting(&failed).await?;
            failed.state
        } else {
            let fingerprint = params.document_fingerprint.as_deref();
            let structure = params.structure.clone().and_then(|s| serde_json::from_value(s).ok());
            let structure = structure.filter(|_| params.encrypted && params.pages.is_empty());
            if renders::accept(&render, &params.pages, fingerprint, &params.warnings, structure.as_ref())
                .await?
                .is_none()
            {
                return Ok(Lost);
            }
            // `verifying` while the job checks the images; already finished where jobs run inline (tests).
            Render::find(id).await?.map_or_else(|| "failed".to_string(), |r| r.state)
        };
        Ok::<_, laravel::Error>(Answered(json!({ "state": state })))
    }
    .await;
    match result {
        Ok(Answered(body)) => axum::Json(body).into_response(),
        Ok(Refused(m)) => error(StatusCode::BAD_REQUEST, "Bad Request", m),
        Ok(Lost) => unauthorized("not this render's claim"),
        Err(e) => server(&e),
    }
}

/// How a report went: answered with the render's state, refused (the render fails), or lost to a new claim.
enum Completed {
    Answered(serde_json::Value),
    Refused(String),
    Lost,
}
use Completed::{Answered, Lost, Refused};
