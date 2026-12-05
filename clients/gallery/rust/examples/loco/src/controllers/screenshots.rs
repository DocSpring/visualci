use std::sync::Arc;

use askama::Template;
use loco_rs::prelude::*;
use visualci_gallery::Gallery;

#[derive(Template)]
#[template(path = "screenshots.html")]
struct ScreenshotsPage<'a> {
    gallery: &'a Gallery,
}

async fn index(SharedStore(gallery): SharedStore<Arc<Gallery>>) -> Result<Response> {
    let page = ScreenshotsPage { gallery: &gallery };
    format::html(&page.render().map_err(Error::wrap)?)
}

pub fn routes() -> Routes {
    Routes::new().prefix("screenshots").add("/", get(index))
}
