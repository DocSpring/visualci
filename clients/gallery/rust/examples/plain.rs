//! A screenshots page rendered at build time, for a static site or a build script:
//!
//!     cargo run --example plain --features fetch > public/screenshots/index.html
//!
//! It exits with an error, and writes nothing, when the manifest can't be read.

// region: page
use std::time::Duration;

use visualci_gallery::{Error, Gallery, Options};

const MANIFEST: &str = "https://app.visualci.com/g/acme/web/gallery.json";

pub fn page(manifest_url: &str) -> Result<String, Error> {
    // Three tries, 20 seconds each. Err when VisualCI can't be read or the manifest has nothing to show.
    let manifest = visualci_gallery::fetch(manifest_url, Duration::from_secs(20), 3)?;
    let gallery = Gallery::new(&manifest, &Options::default())?;
    Ok(format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Screenshots</title>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/@visualci-com/gallery@0.11.0/dist/gallery.css">
</head>
<body>
{gallery}<script src="https://cdn.jsdelivr.net/npm/@visualci-com/gallery@0.11.0/dist/gallery.iife.js"></script>
<script>document.querySelectorAll("[data-vg]").forEach(function (el) {{ VisualCIGallery.hydrate(el); }});</script>
</body>
</html>
"#
    ))
}

fn main() -> std::process::ExitCode {
    match page(MANIFEST) {
        Ok(html) => {
            print!("{html}");
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
// endregion: page
