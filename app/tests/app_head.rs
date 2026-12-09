//! `app_head()`: the built stylesheets and the theme script that server-rendered pages (the OAuth consent page) take
//! from the frontend's build.
use app::http::app_head::{stylesheets, tags, theme_script};
use serde_json::json;

#[test]
fn the_entry_and_its_imports_give_each_stylesheet_once() {
    let manifest = json!({
        "index.html": { "file": "assets/main-a.js", "css": ["assets/main-a.css"], "imports": ["_vendor", "_shared"] },
        "_vendor": { "file": "assets/vendor-b.js", "imports": ["_shared"] },
        "_shared": { "file": "assets/shared-c.js", "css": ["assets/shared-c.css", "assets/main-a.css"] },
        "landing.html": { "file": "assets/landing-d.js", "css": ["assets/landing-d.css"] },
    });
    assert_eq!(stylesheets(&manifest, "index.html"), ["assets/shared-c.css", "assets/main-a.css"]);
    assert!(stylesheets(&manifest, "missing.html").is_empty());
}

#[test]
fn the_theme_script_comes_byte_for_byte() {
    let html = "<head><script>window.plausible=1</script>\n<script>\n  try { var t = localStorage.getItem('vci-theme') } catch (e) {}\n</script></head>";
    assert_eq!(
        theme_script(html),
        Some("<script>\n  try { var t = localStorage.getItem('vci-theme') } catch (e) {}\n</script>")
    );
    assert_eq!(theme_script("<script>window.plausible=1</script>"), None);
}

#[test]
fn the_tags_link_each_stylesheet_from_the_root() {
    let manifest = json!({ "index.html": { "file": "assets/main-a.js", "css": ["assets/main-a.css"] } });
    let html = "<script>localStorage.getItem('vci-theme')</script>";
    assert_eq!(
        tags(&manifest, html),
        "<script>localStorage.getItem('vci-theme')</script><link rel=\"stylesheet\" crossorigin href=\"/assets/main-a.css\">"
    );
}
