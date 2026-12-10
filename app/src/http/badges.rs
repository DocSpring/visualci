//! README badges on the app host (`domain::badges`): `/badge/<org>/<project>.svg` (coverage) and
//! `/badge/<org>/<project>/status.svg` (status), each also as `.json` in shields.io's endpoint format.
//!
//! An SVG takes `?style=flat|flat-square|for-the-badge`; any other query string (and any on the JSON) is redirected to
//! the URL without it, so each badge has a handful of cached answers and a purge can name them all. A public project's
//! answer is cached by Cloudflare for a day and purged when a default-branch build changes; browsers and GitHub's
//! image proxy check again after a minute. A private or unknown project's answer is the same neutral badge with the
//! same headers, cached for a minute. The gallery's per-address rate limit applies.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use laravel::http::Request;
use laravel::prelude::*;

use crate::domain::badges::{self, Badge, Kind, STYLES};

/// A public project's badge: Cloudflare keeps it until a purge, browsers for a minute.
const PUBLIC: &str = "public, max-age=60, s-maxage=86400";
/// A private or unknown project's badge, and the redirects.
const BRIEF: &str = "public, max-age=60, s-maxage=60";

pub fn routes(route: &mut Router) {
    route.get("/badge/{org}/{file}", coverage);
    route.get("/badge/{org}/{project}/{file}", status);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Svg,
    Json,
}

fn format_of(file: &str) -> Option<(&str, Format)> {
    if let Some(stem) = file.strip_suffix(".svg") {
        Some((stem, Format::Svg))
    } else {
        file.strip_suffix(".json").map(|stem| (stem, Format::Json))
    }
}

pub async fn coverage(Params((org, file)): Params<(String, String)>, request: Request) -> Response {
    match format_of(&file) {
        Some((project, format)) => answer(&request, &org, project, Kind::Coverage, format).await,
        None => not_found(),
    }
}

pub async fn status(Params((org, project, file)): Params<(String, String, String)>, request: Request) -> Response {
    match format_of(&file) {
        Some(("status", format)) => answer(&request, &org, &project, Kind::Status, format).await,
        _ => not_found(),
    }
}

fn not_found() -> Response {
    let mut r = (StatusCode::NOT_FOUND, "not found").into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// The style a query string names, when it's only that: `Some("")` for none.
fn style_of(request: &Request, format: Format) -> Option<&str> {
    match (request.uri().query(), format) {
        (None, _) => Some(""),
        (Some(q), Format::Svg) => q.strip_prefix("style=").filter(|s| STYLES.contains(s)),
        (Some(_), Format::Json) => None,
    }
}

fn redirect(to: &str) -> Response {
    let mut r = StatusCode::MOVED_PERMANENTLY.into_response();
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(to) {
        h.insert(header::LOCATION, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(BRIEF));
    shared(r)
}

/// Any page may embed or fetch a badge.
fn shared(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::HeaderName::from_static("cross-origin-resource-policy"), HeaderValue::from_static("cross-origin"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    r
}

fn render(badge: &Badge, format: Format, style: &str, cache: &'static str) -> Response {
    let (body, content_type) = match format {
        Format::Svg => (badge.svg(style), "image/svg+xml; charset=utf-8"),
        Format::Json => (badge.endpoint().to_string(), "application/json"),
    };
    let mut r = body.into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    // Opened on its own, an SVG runs nothing.
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; img-src data:; style-src 'unsafe-inline'; sandbox"),
    );
    shared(r)
}

async fn answer(request: &Request, org: &str, project: &str, kind: Kind, format: Format) -> Response {
    if !crate::http::gallery::allowed(&request.ip().to_string()) {
        let mut r = (StatusCode::TOO_MANY_REQUESTS, "slow down").into_response();
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return shared(r);
    }
    let Some(style) = style_of(request, format) else { return redirect(request.uri().path()) };
    match found(org, project, kind).await {
        Ok(Found::Badge(badge)) => render(&badge, format, style, PUBLIC),
        Ok(Found::Moved(slug)) => {
            let ext = if format == Format::Svg { "svg" } else { "json" };
            let mut to = badges::url("", &slug, project, kind, ext);
            if let Some(q) = request.uri().query() {
                to = format!("{to}?{q}");
            }
            redirect(&to)
        }
        Ok(Found::Nothing) => render(&Badge::unknown(), format, style, BRIEF),
        Err(e) => {
            tracing::error!(error = %e, "badge request failed");
            let mut r = render(&Badge::unknown(), format, style, BRIEF);
            r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            r
        }
    }
}

enum Found {
    Badge(Badge),
    /// The organization's slug now, when `org` is one it had before a rename (and the project is public there).
    Moved(String),
    Nothing,
}

async fn found(org: &str, project: &str, kind: Kind) -> laravel::Result<Found> {
    let Some((_, p)) = badges::public_project(org, project).await? else {
        if let Some(slug) = crate::models::Organization::renamed_from(org).await?
            && badges::public_project(&slug, project).await?.is_some()
        {
            return Ok(Found::Moved(slug));
        }
        return Ok(Found::Nothing);
    };
    let badge = match kind {
        Kind::Coverage => badges::coverage(&p).await?,
        Kind::Status => badges::status(&p).await?,
    };
    Ok(Found::Badge(badge))
}
