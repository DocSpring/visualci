//! JSON, JavaScript and CSS gzipped by the app (sc-11292). Cloudflare compresses for the browser either way, but the
//! app sent it everything uncompressed, and the bytes crossing to Cloudflare were on the critical path of first loads:
//! - a big project's answer is 216 KB (10 KB gzipped): it reached the browser 100 to 140 ms after its first byte, on
//!   every project and build page;
//! - an edge without the app's script in its cache (each one, after each deploy) took 300 ms for it, not 60 ms.
//!
//! Only those types, of a known size from 1 KB to 16 MB: live streams, files, images and the HTML shell go as they were.

use std::io::Write;

use axum::body::{Body, HttpBody};
use axum::http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, VARY};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use laravel::http::{IntoResponse, Request, Response};

/// The content types compressed: text the app sends in bulk.
const TYPES: [&str; 4] = ["application/json", "text/javascript", "application/javascript", "text/css"];
/// Sizes compressed, in bytes: below, gzip's header outweighs what it saves; above, it's no answer of ours.
const SIZES: std::ops::RangeInclusive<u64> = 1024..=16 * 1024 * 1024;

/// Whether an answer's content type is one of [`TYPES`].
fn compressible(headers: &HeaderMap) -> bool {
    let kind = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let kind = kind.split(';').next().unwrap_or("").trim();
    TYPES.iter().any(|t| kind.eq_ignore_ascii_case(t))
}

/// Whether the client takes gzip: `gzip` in `Accept-Encoding`, with a q-value above 0 when it has one.
fn takes_gzip(accept: &str) -> bool {
    accept.split(',').any(|part| {
        let mut bits = part.split(';').map(str::trim);
        let named = bits.next().is_some_and(|name| name.eq_ignore_ascii_case("gzip"));
        let q = bits.find_map(|p| p.replace(' ', "").strip_prefix("q=").and_then(|q| q.parse::<f32>().ok()));
        named && q.is_none_or(|q| q > 0.0)
    })
}

/// Whether the client takes gzip, from its request's `Accept-Encoding`.
#[must_use]
pub fn wanted(request: &Request) -> bool {
    request.header(ACCEPT_ENCODING).is_some_and(takes_gzip)
}

/// The answer gzipped, when the client takes it (`wanted`) and it's one of [`TYPES`], of a known size in [`SIZES`].
/// `security_headers` finishes every answer with it: a middleware of its own made the chain one step deeper, which in
/// a debug build overflowed the deepest test's stack (finalizing a fork's build).
pub async fn gzip(wanted: bool, response: Response) -> Response {
    let size = response.body().size_hint().exact();
    if !wanted
        || !compressible(response.headers())
        || response.headers().contains_key(CONTENT_ENCODING)
        || !size.is_some_and(|s| SIZES.contains(&s))
    {
        return response;
    }
    let (mut parts, body) = response.into_http().into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, usize::MAX).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut encoder = flate2::write::GzEncoder::new(Vec::with_capacity(bytes.len() / 8), flate2::Compression::fast());
    let Ok(zipped) = encoder.write_all(&bytes).and_then(|()| encoder.finish()) else {
        return Response::new(axum::http::Response::from_parts(parts, Body::from(bytes)));
    };
    parts.headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    parts.headers.append(VARY, HeaderValue::from_static("accept-encoding"));
    parts.headers.remove(CONTENT_LENGTH);
    Response::new(axum::http::Response::from_parts(parts, Body::from(zipped)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(kind: &str) -> bool {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, kind.parse().unwrap());
        compressible(&headers)
    }

    #[test]
    fn compresses_json_scripts_and_styles_only() {
        for kind in ["application/json", "application/json; charset=utf-8", "text/javascript", "text/css"] {
            assert!(of(kind), "{kind}");
        }
        for kind in ["text/event-stream", "text/html; charset=utf-8", "image/png", "application/pdf", "application/zip"]
        {
            assert!(!of(kind), "{kind}");
        }
    }

    #[test]
    fn reads_accept_encoding() {
        for yes in ["gzip", "gzip, deflate, br", "br;q=1.0, gzip;q=0.8", "GZIP"] {
            assert!(takes_gzip(yes), "{yes}");
        }
        for no in ["", "br, zstd", "gzip;q=0", "gzip; q=0.0", "x-gzip-not"] {
            assert!(!takes_gzip(no), "{no}");
        }
    }
}
