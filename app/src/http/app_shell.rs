//! The React app (sc-8900): Laravel serves the built frontend's files from `public/` as they are, and any other page
//! path gets the app's `index.html`, so client-side routes such as `/docspring/billing` load. A path that names a file
//! (`/favicon.ico`, `/logo.png`) and isn't there gets a 404 instead of the page: crawlers would take the HTML for the
//! file, and Cloudflare caches by extension for hours. So does anything under `/api/`, and anything but GET or HEAD.

use axum::http::{Method, Uri};

/// Whether the path's last segment names a file (`logo.png`), other than an HTML page.
#[must_use]
pub fn names_a_file(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .and_then(|last| last.rsplit_once('.'))
        .is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && !ext.eq_ignore_ascii_case("html"))
}

/// The web group's fallback.
pub async fn app_shell(method: Method, uri: Uri) -> laravel::Result<laravel::http::Response> {
    let path = uri.path();
    if !(method == Method::GET || method == Method::HEAD) || names_a_file(path) || path.starts_with("/api/") {
        return Err(laravel::abort(404));
    }
    let page = laravel::config().app.public_path("index.html");
    let html = tokio::fs::read_to_string(&page).await.map_err(|_| laravel::abort(404))?;
    Ok(laravel::http::Response::new(laravel::view::Html::raw(html)).with_header("cache-control", "no-cache"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_paths_are_told_apart_from_pages() {
        for page in ["/", "/docspring/billing", "/account", "/docs.html", "/a.b/c"] {
            assert!(!names_a_file(page), "{page}");
        }
        for file in ["/favicon.ico", "/logo.png", "/assets/app-1234.js", "/robots.txt"] {
            assert!(names_a_file(file), "{file}");
        }
    }
}
