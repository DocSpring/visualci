//! Public galleries on the app host: `/g/<org>/<project>.json` (the manifest) and `/g/<org>/<project>/<path>` (one
//! published screenshot, always its approved default-branch version). See `models::gallery`.
//!
//! Cloudflare caches both for a day (`s-maxage`) and VisualCI purges a URL when an approval changes it
//! (`workers::gallery_purge`), so the origin sees only misses. Each image the origin serves costs its organization one
//! credit, recorded even when it's out of credits: a customer's page must keep working. Nothing else is served: no
//! query parameters, no other variants, and a per-address rate limit, so the URLs can't be used to bill a customer for
//! junk or as free image hosting.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use loco_rs::prelude::*;

use crate::{
    blobstore::BlobStore,
    models::{gallery, organizations, projects},
    settings::Settings,
};

/// Cloudflare keeps a copy for a day; browsers check again after five minutes, since a purge doesn't reach them.
const CACHE: &str = "public, max-age=300, s-maxage=86400";
/// Requests per address per minute, per web process.
const PER_MINUTE: u32 = 120;

/// The caller's address: Cloudflare's header, else the proxy's.
fn caller(headers: &HeaderMap) -> String {
    ["cf-connecting-ip", "x-forwarded-for"]
        .iter()
        .find_map(|h| headers.get(*h).and_then(|v| v.to_str().ok()))
        .and_then(|v| v.split(',').next())
        .map_or_else(String::new, |v| v.trim().to_string())
}

/// Whether this address may make another request now.
fn allowed(address: &str) -> bool {
    static WINDOWS: OnceLock<Mutex<HashMap<String, (Instant, u32)>>> = OnceLock::new();
    let mut windows = WINDOWS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if windows.len() > 50_000 {
        windows.retain(|_, (start, _)| now.duration_since(*start) < Duration::from_secs(60));
    }
    let entry = windows.entry(address.to_string()).or_insert((now, 0));
    if now.duration_since(entry.0) >= Duration::from_secs(60) {
        *entry = (now, 0);
    }
    entry.1 += 1;
    entry.1 <= PER_MINUTE
}

/// A refusal (404) is never cached: a screenshot published a minute later must show up at once, and the approval's
/// purge only knows the URLs it published. The rate limit keeps junk URLs off the origin instead.
fn status(code: StatusCode, message: &'static str) -> Response {
    let mut r = (code, message).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

async fn guard(headers: &HeaderMap, uri: &Uri) -> Option<Response> {
    if uri.query().is_some() {
        return Some(status(StatusCode::NOT_FOUND, "not found"));
    }
    if !allowed(&caller(headers)) {
        let mut r = (StatusCode::TOO_MANY_REQUESTS, "slow down").into_response();
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return Some(r);
    }
    None
}

async fn project_of(ctx: &AppContext, org: &str, project: &str) -> Option<projects::Model> {
    projects::Model::find_by_slugs(&ctx.db, org, project).await.ok().filter(|p| p.gallery_enabled)
}

/// `/g/<org>/<project>.json`
#[debug_handler]
async fn manifest(
    State(ctx): State<AppContext>,
    Path((org, file)): Path<(String, String)>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Response> {
    if let Some(r) = guard(&headers, &uri).await {
        return Ok(r);
    }
    let Some(slug) = file.strip_suffix(".json") else { return Ok(status(StatusCode::NOT_FOUND, "not found")) };
    let Some(project) = project_of(&ctx, &org, slug).await else {
        return Ok(status(StatusCode::NOT_FOUND, "no public gallery"));
    };
    let published = gallery::published(&ctx.db, &project).await?;
    if published.items.is_empty() {
        return Ok(status(StatusCode::NOT_FOUND, "no public gallery"));
    }
    let settings = Settings::from_context(&ctx)?;
    let body = published.manifest(settings.app_url(), &org, slug);
    let mut r = Json(body).into_response();
    let h = r.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    Ok(r)
}

/// `/g/<org>/<project>/<path>`: one published screenshot.
#[debug_handler]
async fn image(
    State(ctx): State<AppContext>,
    Path((org, slug, path)): Path<(String, String, String)>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Response> {
    if let Some(r) = guard(&headers, &uri).await {
        return Ok(r);
    }
    let Some(project) = project_of(&ctx, &org, &slug).await else {
        return Ok(status(StatusCode::NOT_FOUND, "not found"));
    };
    let published = gallery::published(&ctx.db, &project).await?;
    let Some(item) = published.find(&path) else { return Ok(status(StatusCode::NOT_FOUND, "not found")) };
    let etag = format!("\"{}\"", item.sha256);
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str()) {
        let mut r = StatusCode::NOT_MODIFIED.into_response();
        r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
        return Ok(r);
    }
    let bytes = BlobStore::from_context(&ctx)?.get(&item.sha256).await?;
    // The type the bytes are, never the one a client declared: this is the app's own origin, where HTML would run.
    let content_type = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => return Ok(status(StatusCode::NOT_FOUND, "not found")),
    };
    // Served from VisualCI's own servers: a credit, kept even when the organization is out of them.
    let spender = Some(organizations::Spender::of(&project));
    organizations::Model::spend(
        &ctx.db,
        project.organization_id,
        1,
        "gallery",
        Some(&format!("{slug}/{path}")),
        spender,
    )
    .await?;
    let mut r = bytes.into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, v);
    }
    Ok(r)
}

pub fn routes() -> Routes {
    Routes::new().add("/g/{org}/{file}", get(manifest)).add("/g/{org}/{project}/{*path}", get(image))
}
