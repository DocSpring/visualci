//! Public galleries on the app host: `/g/<org>/<project>/gallery.json` (the manifest; also at `/g/<org>/<project>.json`,
//! its URL before ad blockers turned out to block it for projects named like analytics tools) and
//! `/g/<org>/<project>/<path>` (one published screenshot, always its approved default-branch version, or its thumbnail
//! at `<path>.thumb.webp` in place of the extension, or a published PDF, `<name>.pdf`, and its pages,
//! `<name>/page-<n>.png`). See `domain::gallery` and `domain::gallery_thumbs`.
//!
//! The manifest gives each image's URL with its version, `?v=<the first 12 hex digits of the file's SHA-256>`
//! (`gallery::versioned`): a new picture gets a new URL. A URL whose version is the file served now is cached for a
//! year (`immutable`); one naming an older version is redirected to the current one, never served the old file (a
//! baseline can be replaced to take something out of it). Without a version, and for the manifests, caches keep a copy
//! for a minute, so the URL that always serves the latest picture never shows an old one for long; VisualCI also
//! purges a URL when an approval changes it (`jobs::purge_gallery`). Cloudflare's cache key keeps the query string.
//!
//! Each image the origin serves costs its organization one credit, added to the project's row for the day and recorded
//! even when it's out of credits: a customer's page must keep working. Nothing else is served: no other variants, a URL
//! with any other query string is redirected to the same URL without it (a tracking parameter works, and computes and
//! costs nothing), and a per-address rate limit, so the URLs can't be used to bill a customer for junk or as free image
//! hosting. Every answer may be read from any origin.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use laravel::http::Request;
use laravel::prelude::*;

use crate::domain::gallery;
use crate::storage::BlobStore;

/// A manifest, an image without its version, and the redirects: browsers and Cloudflare check again after a minute.
const CACHE: &str = "public, max-age=60, s-maxage=60";
/// An image at the version it is (`?v=`), and a gallery version's images: they never change, so cached for a year.
const FOREVER: &str = "public, max-age=31536000, immutable";

pub fn routes(route: &mut Router) {
    route.get("/g/{org}/{file}", manifest);
    route.get("/g/{org}/{project}/{*path}", image);
}

/// Whether this address may make another request now (a gallery or badge request).
pub(crate) fn allowed(address: &str) -> bool {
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
    entry.1 <= laravel::config().section::<crate::config::Gallery>().per_minute
}

/// Any page may read a gallery answer: an image in an `<img>`, the manifest with `fetch`.
fn public(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::HeaderName::from_static("cross-origin-resource-policy"), HeaderValue::from_static("cross-origin"));
    r
}

/// A refusal (404) is never cached: a screenshot published a minute later must show up at once, and the approval's
/// purge only knows the URLs it published. The rate limit keeps junk URLs off the origin instead.
fn status(code: StatusCode, message: &'static str) -> Response {
    let mut r = (code, message).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    public(r)
}

fn server(e: &laravel::Error) -> Response {
    tracing::error!(error = %e, "gallery request failed");
    status(StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error")
}

/// The version a URL names (`?v=…`), when its query is that and nothing else.
fn version_param(request: &Request) -> Option<&str> {
    request.uri().query()?.strip_prefix("v=").filter(|v| !v.contains('&'))
}

/// `versions`: whether the URL may name a version (an image's may; a manifest's has none).
fn guard(request: &Request, versions: bool) -> Option<Response> {
    // The caller: the request's address resolved through the trusted proxies (`VISUALCI_TRUSTED_PROXIES`). Behind Cloudflare's
    // tunnel and Envoy, that's the client Cloudflare names (no hop comes from Cloudflare's own ranges), and a client
    // can't choose it by sending headers of its own.
    if !allowed(&request.ip().to_string()) {
        let mut r = status(StatusCode::TOO_MANY_REQUESTS, "slow down");
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return Some(r);
    }
    // `?utm_source=…`: the same URL without its query, cached like a gallery answer, so each query string costs the
    // origin one redirect a minute and never a computation or a credit. An image's `?v=` alone is its version.
    if request.uri().query().is_some() && !(versions && version_param(request).is_some()) {
        let mut r = StatusCode::MOVED_PERMANENTLY.into_response();
        let h = r.headers_mut();
        h.insert(header::LOCATION, HeaderValue::from_str(request.uri().path()).ok()?);
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
        return Some(public(r));
    }
    None
}

/// A permanent redirect to the same gallery URL under the organization's new slug, when `org` is one it had before
/// a rename. Cached like a gallery answer, so a page that still embeds the old URL costs the origin one request a day.
async fn moved(org: &str, project: &str, to: impl Fn(&str, &str) -> String) -> laravel::Result<Option<Response>> {
    let Some(slug) = crate::models::Organization::renamed_from(org).await? else { return Ok(None) };
    // Only to a gallery that's there: a junk or private project name gets the 404 it always did
    if gallery::project_by_slugs(&slug, project).await?.is_none() {
        return Ok(None);
    }
    let to = to(crate::http::api::builds::app_url().trim_end_matches('/'), &slug);
    let mut r = StatusCode::MOVED_PERMANENTLY.into_response();
    let h = r.headers_mut();
    h.insert(header::LOCATION, HeaderValue::from_str(&to).map_err(|e| laravel::Error::msg(e.to_string()))?);
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    Ok(Some(public(r)))
}

/// `/g/<org>/<project>.json` and `/g/<org>/<project>@<key>.json`: the manifest's URLs before 0.7.3, still served.
pub async fn manifest(Params((org, file)): Params<(String, String)>, request: Request) -> Response {
    if let Some(r) = guard(&request, false) {
        return r;
    }
    let Some(slug) = file.strip_suffix(".json") else { return status(StatusCode::NOT_FOUND, "not found") };
    match slug.split_once('@') {
        Some((slug, key)) => answer(version_manifest(&org, slug, key).await),
        None => latest_manifest(&org, slug, gallery::legacy_manifest_url).await,
    }
}

/// `gallery.json` or `gallery@<key>.json`, the manifest files in a project's folder: the key, if any.
fn manifest_file(path: &str) -> Option<Option<&str>> {
    let name = path.strip_suffix(".json")?;
    if name == "gallery" {
        return Some(None);
    }
    name.strip_prefix("gallery@").filter(|key| !key.is_empty() && !key.contains('/')).map(Some)
}

fn answer(r: laravel::Result<Response>) -> Response {
    r.unwrap_or_else(|e| server(&e))
}

/// The project's manifest, its latest published screenshots. `url` makes the manifest's URL under an organization's
/// new slug, for the redirect after a rename.
async fn latest_manifest(org: &str, slug: &str, url: fn(&str, &str, &str) -> String) -> Response {
    let published = async {
        let Some((_, project)) = gallery::project_by_slugs(org, slug).await? else { return Ok(None) };
        let published = gallery::published(&project).await?;
        let thumbs = gallery::thumbs(project.id).await?;
        // One that should have a thumbnail and doesn't yet (made in the background; purged into the manifest after).
        if published.items.iter().any(|i| i.wants_thumb() && !thumbs.contains_key(&i.sha256)) {
            crate::domain::gallery_thumbs::request(project.id).await;
        }
        let versions = crate::domain::gallery_versions::list(project.id).await?;
        Ok::<_, laravel::Error>(Some((published, thumbs, versions, project.public)))
    }
    .await;
    match published {
        Ok(Some((p, thumbs, versions, public_builds))) if !p.is_empty() => {
            let app_url = crate::http::api::builds::app_url();
            // Links to the builds only when they're public, as the build pages check (sc-10006).
            let mut body = p.manifest(&app_url, org, slug, &thumbs, public_builds);
            // Only once the project has reported one (sc-9563).
            if !versions.is_empty() {
                body["versions"] = crate::domain::gallery_versions::listed(&app_url, org, slug, &versions);
            }
            let mut r = axum::Json(body).into_response();
            r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
            public(r)
        }
        Ok(_) => match moved(org, slug, |app, org| url(app, org, slug)).await {
            Ok(Some(r)) => r,
            Ok(None) => status(StatusCode::NOT_FOUND, "no public gallery"),
            Err(e) => server(&e),
        },
        Err(e) => server(&e),
    }
}

/// `/g/<org>/<project>/gallery@<key>.json`: a version's manifest, as it was recorded.
async fn version_manifest(org: &str, slug: &str, key: &str) -> laravel::Result<Response> {
    use crate::domain::gallery_versions as versions;
    let Some((_, project)) = gallery::project_by_slugs(org, slug).await? else {
        return Ok(status(StatusCode::NOT_FOUND, "not found"));
    };
    let Some(version) = versions::find(project.id, key).await? else {
        return Ok(status(StatusCode::NOT_FOUND, "no such version"));
    };
    let frozen = versions::frozen(&version).await?;
    // A thumbnail still to make: the background sync is asked again (it may have been missed).
    if !frozen.complete {
        crate::domain::gallery_thumbs::request(project.id).await;
    }
    let all = versions::list(project.id).await?;
    let body = versions::manifest(&crate::http::api::builds::app_url(), org, slug, &version, &frozen, &all);
    let mut r = axum::Json(body).into_response();
    // The versions list it carries changes when a newer version is recorded, and a thumbnail fills in once it's made
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    Ok(public(r))
}

/// `/g/<org>/<project>/<path>`: one published screenshot.
pub async fn image(Params((org, slug, path)): Params<(String, String, String)>, request: Request) -> Response {
    // The manifest, in the project's folder. Never a screenshot's path: those are images.
    let manifest = if slug.contains('@') { None } else { manifest_file(&path) };
    if let Some(r) = guard(&request, manifest.is_none()) {
        return r;
    }
    if let Some(key) = manifest {
        return match key {
            Some(key) => answer(version_manifest(&org, &slug, key).await),
            None => latest_manifest(&org, &slug, gallery::manifest_url).await,
        };
    }
    let asked = Asked {
        path: request.uri().path(),
        version: version_param(&request),
        if_none_match: request.header(header::IF_NONE_MATCH),
    };
    match serve(&org, &slug, &path, asked).await {
        Ok(r) => r,
        Err(e) => server(&e),
    }
}

/// What an image request asked for: its path (for a redirect to its current version), the version it named, and the
/// ETag it already has.
struct Asked<'a> {
    path: &'a str,
    version: Option<&'a str>,
    if_none_match: Option<&'a str>,
}

async fn serve(org: &str, slug: &str, path: &str, asked: Asked<'_>) -> laravel::Result<Response> {
    let (slug, key) = match slug.split_once('@') {
        Some((slug, key)) => (slug, Some(key)),
        None => (slug, None),
    };
    let Some((_, project)) = gallery::project_by_slugs(org, slug).await? else {
        if let Some(r) = moved(org, slug, |app, org| gallery::item_url(app, org, slug, path)).await? {
            return Ok(r);
        }
        return Ok(status(StatusCode::NOT_FOUND, "not found"));
    };
    // A version's image: its own, frozen, so cached for good.
    if let Some(key) = key {
        let Some(version) = crate::domain::gallery_versions::find(project.id, key).await? else {
            return Ok(status(StatusCode::NOT_FOUND, "not found"));
        };
        let frozen = crate::domain::gallery_versions::frozen(&version).await?;
        let sha256 = if let Some(item) = frozen.published.find(path) {
            item.sha256.clone()
        } else if let Some(Some(thumb)) =
            frozen.published.find_thumb(path).and_then(|item| frozen.thumbs.get(&item.sha256).cloned())
        {
            thumb.sha256
        } else {
            return Ok(status(StatusCode::NOT_FOUND, "not found"));
        };
        return send(&project, &sha256, &asked, FOREVER, Kind::Image).await;
    }
    let published = gallery::published(&project).await?;
    let sha256 = if let Some(item) = published.find(path) {
        item.sha256.clone()
    } else if let Some(item) = published.find_thumb(path) {
        // A thumbnail: served once made. Until then a 404 (never cached), and the request asks for it.
        match gallery::thumbs(project.id).await?.remove(&item.sha256) {
            Some(Some(thumb)) => thumb.sha256,
            // None can be made of this screenshot.
            Some(None) => return Ok(status(StatusCode::NOT_FOUND, "not found")),
            None => {
                crate::domain::gallery_thumbs::request(project.id).await;
                return Ok(status(StatusCode::NOT_FOUND, "not found"));
            }
        }
    } else if let Some(file) = published.find_document_file(path) {
        // A published PDF, or one of its page images
        return match file {
            gallery::File::Pdf { sha256, filename } => {
                send(&project, &sha256, &asked, CACHE, Kind::Pdf(&filename)).await
            }
            gallery::File::Page { sha256 } => send(&project, &sha256, &asked, CACHE, Kind::Image).await,
        };
    } else {
        return Ok(status(StatusCode::NOT_FOUND, "not found"));
    };
    send(&project, &sha256, &asked, CACHE, Kind::Image).await
}

/// What a gallery URL serves: an image (a screenshot, a thumbnail, a PDF's page), or a PDF with the file name it's
/// saved as.
#[derive(Clone, Copy)]
enum Kind<'a> {
    Image,
    Pdf(&'a str),
}

/// Serve one blob of a project's gallery: its bytes as the image or PDF they are (`kind` says which it should be), an
/// ETag, and a credit. Asked for at its
/// own version, cached for good (`cache` is for the URL without one); asked for at another, a redirect to its own.
async fn send(
    project: &crate::models::Project,
    sha256: &str,
    asked: &Asked<'_>,
    cache: &'static str,
    kind: Kind<'_>,
) -> laravel::Result<Response> {
    let current = gallery::version_of(sha256);
    let cache = match asked.version {
        None => cache,
        Some(v) if v == current => FOREVER,
        Some(_) => {
            let mut r = StatusCode::FOUND.into_response();
            let h = r.headers_mut();
            let to = format!("{}?v={current}", asked.path);
            h.insert(header::LOCATION, HeaderValue::from_str(&to).map_err(|e| laravel::Error::msg(e.to_string()))?);
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
            return Ok(public(r));
        }
    };
    let etag = format!("\"{sha256}\"");
    if asked.if_none_match == Some(etag.as_str()) {
        let mut r = StatusCode::NOT_MODIFIED.into_response();
        r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
        return Ok(public(r));
    }
    let bytes = BlobStore::current().await?.get(sha256).await?;
    // The type the bytes are, never the one a client declared: this is the app's own origin, where HTML would run.
    // An Office document's source: its name's type, when the bytes are a ZIP archive (sc-12360)
    let office = match kind {
        Kind::Pdf(filename) => visualci_core::office::content_type(filename, &bytes),
        Kind::Image => None,
    };
    let content_type = match (kind, image::guess_format(&bytes)) {
        (Kind::Pdf(_), _) if bytes.starts_with(b"%PDF-") => "application/pdf",
        (Kind::Pdf(_), _) if office.is_some() => office.unwrap_or_default(),
        (Kind::Image, Ok(image::ImageFormat::Png)) => "image/png",
        (Kind::Image, Ok(image::ImageFormat::Jpeg)) => "image/jpeg",
        (Kind::Image, Ok(image::ImageFormat::WebP)) => "image/webp",
        _ => return Ok(status(StatusCode::NOT_FOUND, "not found")),
    };
    // Served from VisualCI's own servers: a credit, kept even when the organization is out of them, up to the day's
    // cap per project (past it, images are served free).
    let cap = laravel::config().section::<crate::config::Gallery>().daily_credits;
    crate::domain::credits::spend_gallery(project, 1, cap).await?;
    let mut r = bytes.into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    // A PDF is always a download, never shown on this origin: a browser's PDF viewer runs the document's scripts and
    // forms there, and the sandbox above stops Chrome's viewer drawing it at all. Its name is a snapshot's, so only
    // safe characters go in the header.
    if let Kind::Pdf(filename) = kind {
        let safe: String =
            filename.chars().map(|c| if c.is_ascii_alphanumeric() || "._-@".contains(c) { c } else { '_' }).collect();
        if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{safe}\"")) {
            h.insert(header::CONTENT_DISPOSITION, v);
        }
    }
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, v);
    }
    Ok(public(r))
}
