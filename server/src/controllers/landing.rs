//! `/`: the prerendered landing page (frontend/dist/landing.html, built by scripts/prerender.mjs) on the site, and the
//! app (index.html, whose `/` is the list of your organizations) on the app. On a single host (development, a
//! self-hosted install) it picks by the session cookie: the app for someone signed in, the landing page otherwise.

use axum::{Extension, http::header};
use axum_extra::extract::CookieJar;
use loco_rs::prelude::*;

use super::session::SESSION_COOKIE;
use crate::hosts::Host;

const DIST: &str = "frontend/dist";

#[debug_handler]
async fn home(host: Option<Extension<Host>>, jar: CookieJar) -> Result<Response> {
    let landing = format!("{DIST}/landing.html");
    let app = format!("{DIST}/index.html");
    let wants_landing = match host {
        Some(Extension(host)) => host == Host::Site,
        None => jar.get(SESSION_COOKIE).is_none(),
    };
    let file = if wants_landing && std::path::Path::new(&landing).exists() { landing } else { app };
    let html = std::fs::read_to_string(&file).map_err(|e| Error::string(&format!("{file}: {e}")))?;
    Ok(([(header::CACHE_CONTROL, "private, no-cache"), (header::VARY, "Cookie")], axum::response::Html(html))
        .into_response())
}

pub fn routes() -> Routes {
    Routes::new().add("/", get(home))
}
