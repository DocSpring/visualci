//! A server that renders the screenshots page and a homepage band from a manifest it reads once, at startup, so a
//! request never waits on VisualCI:
//!
//!     cargo run --example axum_app --features askama,fetch

use std::sync::Arc;
use std::time::Duration;

use askama::Template;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Html;
use axum::routing::get;
use visualci_gallery::{Error, Gallery, Options};

const MANIFEST: &str = "https://app.visualci.com/g/acme/web/gallery.json";

// region: options
pub fn options() -> Options {
    Options::default()
        .heading_level(1)
        .screen("overview", Some("Overview"), Some("Everything at a glance."))
        .order(&["overview", "access"])
        .group("Web", Some("In the browser"), None, None)
        .group("Mac approver", None, Some("desktop"), Some("contain"))
        .group_order(&["Web", "iPhone"])
        .theme_switch(false)
}
// endregion: options

// region: strip
pub fn band_options() -> Options {
    Options::default().title(None).layout("strip").credit(false).see_all("/screenshots/", None)
}
// endregion: strip

// region: load
#[derive(Clone)]
pub struct Galleries {
    pub page: Arc<Gallery>,
    pub band: Arc<Gallery>,
}

pub fn load(manifest_url: &str) -> Result<Galleries, Error> {
    let manifest = visualci_gallery::fetch(manifest_url, Duration::from_secs(20), 3)?;
    Ok(Galleries {
        page: Arc::new(Gallery::new(&manifest, &options())?),
        band: Arc::new(Gallery::new(&manifest, &band_options())?),
    })
}
// endregion: load

// region: routes
#[derive(Template)]
#[template(path = "screenshots.html")]
struct ScreenshotsPage<'a> {
    gallery: &'a Gallery,
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomePage<'a> {
    band: &'a Gallery,
}

async fn screenshots(State(galleries): State<Galleries>) -> Result<Html<String>, StatusCode> {
    let page = ScreenshotsPage { gallery: &galleries.page };
    page.render().map(Html).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn home(State(galleries): State<Galleries>) -> Result<Html<String>, StatusCode> {
    let page = HomePage { band: &galleries.band };
    page.render().map(Html).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

pub fn app(galleries: Galleries) -> Router {
    Router::new().route("/", get(home)).route("/screenshots/", get(screenshots)).with_state(galleries)
}
// endregion: routes

// region: main
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Before the server listens: when the manifest can't be read, the process exits with the error and the deploy
    // fails, so the running version keeps serving.
    let galleries = tokio::task::spawn_blocking(|| load(MANIFEST)).await??;
    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await?;
    axum::serve(listener, app(galleries)).await?;
    Ok(())
}
// endregion: main
