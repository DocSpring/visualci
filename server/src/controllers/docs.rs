//! `/docs`: the docs, prerendered by `frontend/scripts/prerender.mjs` from `frontend/content/docs`.
//!
//! - `/docs/` and `/docs/<slug>/`: the HTML page (`dist/docs/index.html`, `dist/docs/<slug>/index.html`). Without the
//!   trailing slash, a redirect to it, so relative links and the canonical URL agree.
//! - `/docs/<slug>.md` (and `/docs/index.md`): the page as Markdown, for agents.
//! - Any page with `Accept: text/markdown`: the Markdown too.
//!
//! - `/llms.txt` and `/llms-full.txt`: the docs index and all of it on one page, generated next to `dist/docs`. Served
//!   here rather than by the static middleware, so they're labelled UTF-8 (they contain arrows and quotes).
//!
//! The files come from `$VISUALCI_DOCS_DIR`, else `frontend/dist/docs` (tests point it at a fixture).

use std::path::PathBuf;

use axum::{
    extract::Path,
    http::{HeaderMap, StatusCode, header},
    response::{Html, Redirect},
};
use loco_rs::prelude::*;

fn docs_dir() -> PathBuf {
    std::env::var("VISUALCI_DOCS_DIR").map_or_else(|_| PathBuf::from("frontend/dist/docs"), PathBuf::from)
}

/// A slug from the URL: lowercase words, digits, `-`, `_` and `/` between them. Anything else (`..`, `%`, a leading
/// `/`) isn't a page.
fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && !slug.starts_with('/')
        && !slug.contains("//")
        && slug.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
        && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '/'))
}

fn wants_markdown(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|accept| accept.split(',').any(|t| t.trim().starts_with("text/markdown")))
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CACHE_CONTROL, "no-store")],
        Html(
            "<!doctype html><meta charset=\"utf-8\"><title>Not found · VisualCI docs</title>\
             <p>There's no docs page here. See <a href=\"/docs/\">the docs</a> or \
             <a href=\"/llms.txt\">llms.txt</a>.</p>\n",
        ),
    )
        .into_response()
}

fn markdown(slug: &str) -> Response {
    match std::fs::read_to_string(docs_dir().join(format!("{slug}.md"))) {
        Ok(text) => (
            [
                (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache"),
                (header::VARY, "Accept"),
            ],
            text,
        )
            .into_response(),
        Err(_) => not_found(),
    }
}

fn html_file(slug: &str) -> PathBuf {
    if slug == "index" { docs_dir().join("index.html") } else { docs_dir().join(slug).join("index.html") }
}

fn html(slug: &str) -> Response {
    match std::fs::read_to_string(html_file(slug)) {
        Ok(page) => ([(header::CACHE_CONTROL, "no-cache"), (header::VARY, "Accept")], Html(page)).into_response(),
        Err(_) => not_found(),
    }
}

/// `/docs/<path>`: a page, its Markdown, or a redirect to the page's URL with a trailing slash.
fn serve(path: &str, headers: &HeaderMap) -> Response {
    if let Some(slug) = path.strip_suffix(".md") {
        return if valid_slug(slug) { markdown(slug) } else { not_found() };
    }
    let slug = path.strip_suffix('/').unwrap_or(path);
    let slug = if slug.is_empty() { "index" } else { slug };
    if !valid_slug(slug) {
        return not_found();
    }
    if wants_markdown(headers) {
        return markdown(slug);
    }
    if !path.is_empty() && !path.ends_with('/') {
        return if html_file(slug).exists() {
            Redirect::permanent(&format!("/docs/{slug}/")).into_response()
        } else {
            not_found()
        };
    }
    html(slug)
}

/// `/docs`: a redirect to `/docs/` (or the Markdown, for `Accept: text/markdown`).
#[debug_handler]
async fn docs_without_slash(headers: HeaderMap) -> Result<Response> {
    if wants_markdown(&headers) {
        return Ok(markdown("index"));
    }
    Ok(Redirect::permanent("/docs/").into_response())
}

/// `/docs/`: the docs home. Loco's routes drop a trailing slash, so `App::after_routes` adds this one to the router
/// itself.
pub async fn docs_home(headers: HeaderMap) -> Response {
    serve("", &headers)
}

#[debug_handler]
async fn page(Path(path): Path<String>, headers: HeaderMap) -> Result<Response> {
    Ok(serve(&path, &headers))
}

fn llms_file(name: &str) -> Response {
    let dir = docs_dir();
    let file = dir.parent().map_or_else(|| PathBuf::from(name), |parent| parent.join(name));
    match std::fs::read_to_string(file) {
        Ok(text) => ([(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")], text)
            .into_response(),
        Err(_) => not_found(),
    }
}

async fn llms() -> Response {
    llms_file("llms.txt")
}

async fn llms_full() -> Response {
    llms_file("llms-full.txt")
}

pub fn routes() -> Routes {
    Routes::new()
        .add("/docs", get(docs_without_slash))
        .add("/docs/{*path}", get(page))
        .add("/llms.txt", get(llms))
        .add("/llms-full.txt", get(llms_full))
}

#[cfg(test)]
mod tests {
    use super::valid_slug;

    #[test]
    fn slugs_are_plain_paths() {
        assert!(valid_slug("index"));
        assert!(valid_slug("ci/github-actions"));
        assert!(valid_slug("snapshots/rspec-snapshot"));
        assert!(!valid_slug(""));
        assert!(!valid_slug("../secrets"));
        assert!(!valid_slug("ci/../../etc"));
        assert!(!valid_slug("/etc/passwd"));
        assert!(!valid_slug("ci//x"));
        assert!(!valid_slug("Agents"));
        assert!(!valid_slug("a%2e%2e"));
    }
}
