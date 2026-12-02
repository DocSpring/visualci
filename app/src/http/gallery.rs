//! Public galleries on the app host: `/g/<org>/<project>.json` (the manifest) and `/g/<org>/<project>/<path>` (one
//! published screenshot, always its approved default-branch version). See `domain::gallery`.
//!
//! Cloudflare caches both for a day (`s-maxage`) and VisualCI purges a URL when an approval changes it
//! (`jobs::purge_gallery`), so the origin sees only misses. Each image the origin serves costs its organization one
//! credit, added to the project's row for the day and recorded even when it's out of credits: a customer's page must
//! keep working. Nothing else is served: no query parameters, no other variants, and a per-address rate limit, so the
//! URLs can't be used to bill a customer for junk or as free image hosting. Every answer may be read from any origin.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use std::net::IpAddr;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use laravel::http::Request;
use laravel::prelude::*;

use crate::domain::gallery;
use crate::storage::BlobStore;

/// Cloudflare keeps a copy for a day; browsers check again after five minutes, since a purge doesn't reach them.
const CACHE: &str = "public, max-age=300, s-maxage=86400";
/// Requests per address per minute, per web process.
const PER_MINUTE: u32 = 120;

pub fn routes(route: &mut Router) {
    route.get("/g/{org}/{file}", manifest);
    route.get("/g/{org}/{project}/{*path}", image);
}

/// The caller's address, for the rate limit. `hop` is the address that reached our ingress (the kernel reads it from
/// the trusted proxies' `X-Forwarded-For`): when it's Cloudflare's edge, the client is the one Cloudflare names in
/// `cf-connecting-ip`; from anywhere else that header is the client's own claim, so the hop itself is the caller.
#[must_use]
pub fn caller(hop: IpAddr, cf_connecting_ip: Option<&str>, cloudflare: &[ipnet::IpNet]) -> String {
    let from_cloudflare = cloudflare.iter().any(|n| n.contains(&hop));
    match cf_connecting_ip.map(str::trim).and_then(|v| v.parse::<IpAddr>().ok()) {
        Some(client) if from_cloudflare => client.to_string(),
        _ => hop.to_string(),
    }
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

fn guard(request: &Request) -> Option<Response> {
    if request.uri().query().is_some() {
        return Some(status(StatusCode::NOT_FOUND, "not found"));
    }
    let settings = laravel::config();
    let networks = settings.section::<crate::config::Gallery>().cloudflare_networks();
    if !allowed(&caller(request.ip(), request.header("cf-connecting-ip"), &networks)) {
        let mut r = status(StatusCode::TOO_MANY_REQUESTS, "slow down");
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return Some(r);
    }
    None
}

/// `/g/<org>/<project>.json`
pub async fn manifest(Params((org, file)): Params<(String, String)>, request: Request) -> Response {
    if let Some(r) = guard(&request) {
        return r;
    }
    let Some(slug) = file.strip_suffix(".json") else { return status(StatusCode::NOT_FOUND, "not found") };
    let published = async {
        let Some((_, project)) = gallery::project_by_slugs(&org, slug).await? else { return Ok(None) };
        Ok::<_, laravel::Error>(Some(gallery::published(&project).await?))
    }
    .await;
    match published {
        Ok(Some(p)) if !p.items.is_empty() => {
            let body = p.manifest(&crate::http::api::builds::app_url(), &org, slug);
            let mut r = axum::Json(body).into_response();
            r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
            public(r)
        }
        Ok(_) => status(StatusCode::NOT_FOUND, "no public gallery"),
        Err(e) => server(&e),
    }
}

/// `/g/<org>/<project>/<path>`: one published screenshot.
pub async fn image(Params((org, slug, path)): Params<(String, String, String)>, request: Request) -> Response {
    if let Some(r) = guard(&request) {
        return r;
    }
    match serve(&org, &slug, &path, request.header(header::IF_NONE_MATCH)).await {
        Ok(r) => r,
        Err(e) => server(&e),
    }
}

async fn serve(org: &str, slug: &str, path: &str, if_none_match: Option<&str>) -> laravel::Result<Response> {
    let Some((_, project)) = gallery::project_by_slugs(org, slug).await? else {
        return Ok(status(StatusCode::NOT_FOUND, "not found"));
    };
    let published = gallery::published(&project).await?;
    let Some(item) = published.find(path) else { return Ok(status(StatusCode::NOT_FOUND, "not found")) };
    let etag = format!("\"{}\"", item.sha256);
    if if_none_match == Some(etag.as_str()) {
        let mut r = StatusCode::NOT_MODIFIED.into_response();
        r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
        return Ok(public(r));
    }
    let bytes = BlobStore::current().await?.get(&item.sha256).await?;
    // The type the bytes are, never the one a client declared: this is the app's own origin, where HTML would run.
    let content_type = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => return Ok(status(StatusCode::NOT_FOUND, "not found")),
    };
    // Served from VisualCI's own servers: a credit, kept even when the organization is out of them, up to the day's
    // cap per project (past it, images are served free).
    let cap = laravel::config().section::<crate::config::Gallery>().daily_credits;
    crate::domain::credits::spend_gallery(&project, 1, cap).await?;
    let mut r = bytes.into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, v);
    }
    Ok(public(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloudflare_names_the_client_only_when_the_request_came_from_cloudflare() {
        let cloudflare: Vec<ipnet::IpNet> = vec!["173.245.48.0/20".parse().unwrap(), "2606:4700::/32".parse().unwrap()];
        let edge: IpAddr = "173.245.48.7".parse().unwrap();
        let elsewhere: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(caller(edge, Some("198.51.100.4"), &cloudflare), "198.51.100.4");
        assert_eq!(caller("2606:4700::1".parse().unwrap(), Some("2001:db8::5"), &cloudflare), "2001:db8::5");
        // A client that reaches the origin directly can't pick its own address, however it rotates the header.
        assert_eq!(caller(elsewhere, Some("198.51.100.4"), &cloudflare), "203.0.113.9");
        assert_eq!(caller(elsewhere, Some("198.51.100.5"), &cloudflare), "203.0.113.9");
        assert_eq!(caller(edge, Some("not an address"), &cloudflare), "173.245.48.7");
        assert_eq!(caller(edge, None, &cloudflare), "173.245.48.7");
    }

    #[test]
    fn the_published_cloudflare_ranges_parse() {
        let gallery = crate::config::Gallery { cloudflare_ip_ranges: String::new(), daily_credits: 1 };
        assert_eq!(gallery.cloudflare_networks().len(), crate::config::CLOUDFLARE_IP_RANGES.split(',').count());
    }
}
