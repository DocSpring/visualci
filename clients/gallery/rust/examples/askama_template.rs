//! A screenshots page from a manifest a build step saved, through an Askama template (templates/screenshots.html):
//!
//!     curl -fsS https://app.visualci.com/g/acme/web/gallery.json -o screenshots.json
//!     cargo run --example askama_template --features askama -- screenshots.json > public/screenshots/index.html

// region: page
use askama::Template;
use visualci_gallery::{Gallery, Options};

#[derive(Template)]
#[template(path = "screenshots.html")]
pub struct ScreenshotsPage {
    pub gallery: Gallery,
}

pub fn render_page(manifest_path: &str) -> Result<String, Box<dyn std::error::Error>> {
    let manifest = std::fs::read_to_string(manifest_path).map_err(|e| format!("couldn't read {manifest_path}: {e}"))?;
    let gallery = Gallery::from_json(&manifest, &Options::default())?;
    Ok(ScreenshotsPage { gallery }.render()?)
}
// endregion: page

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "screenshots.json".to_string());
    print!("{}", render_page(&path)?);
    Ok(())
}
