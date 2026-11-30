//! `/`: the prerendered landing page (frontend/dist/landing.html, built by scripts/prerender.mjs) for visitors without
//! a session, so the page arrives as HTML instead of a loading spinner; the app (index.html) for everyone else, whose
//! `/` is the list of their organizations.

use axum::http::header;
use axum_extra::extract::CookieJar;
use loco_rs::prelude::*;

use super::session::SESSION_COOKIE;

const DIST: &str = "frontend/dist";

#[debug_handler]
async fn home(jar: CookieJar) -> Result<Response> {
    let signed_in = jar.get(SESSION_COOKIE).is_some();
    let landing = format!("{DIST}/landing.html");
    let app = format!("{DIST}/index.html");
    let file = if signed_in || !std::path::Path::new(&landing).exists() { app } else { landing };
    let html = std::fs::read_to_string(&file).map_err(|e| Error::string(&format!("{file}: {e}")))?;
    Ok((
        [(header::CACHE_CONTROL, "private, no-cache"), (header::VARY, "Cookie")],
        axum::response::Html(html),
    )
        .into_response())
}

pub fn routes() -> Routes {
    Routes::new().add("/", get(home))
}
