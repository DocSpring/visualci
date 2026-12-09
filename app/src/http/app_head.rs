//! The app's look for pages the server renders from a template (the OAuth consent page,
//! `resources/views/vendor/oauth/authorize.html`): the stylesheets the built frontend's Vite manifest lists for the
//! app's entry (`index.html` and the chunks it imports), and the app's inline theme script exactly as the built
//! `index.html` has it, so the Content-Security-Policy's hash for that script (`super::security`) covers it here too.
//! Templates call `app_head()`; read once at boot ([`load`]).

use std::collections::BTreeSet;
use std::sync::OnceLock;

static HEAD: OnceLock<String> = OnceLock::new();

/// The built stylesheets of `entry` and every chunk it imports, in the manifest's order, from the manifest's JSON.
#[must_use]
pub fn stylesheets(manifest: &serde_json::Value, entry: &str) -> Vec<String> {
    fn walk(manifest: &serde_json::Value, key: &str, seen: &mut BTreeSet<String>, out: &mut Vec<String>) {
        if !seen.insert(key.to_string()) {
            return;
        }
        let Some(chunk) = manifest.get(key) else { return };
        for import in chunk.get("imports").and_then(|i| i.as_array()).into_iter().flatten() {
            if let Some(k) = import.as_str() {
                walk(manifest, k, seen, out);
            }
        }
        for css in chunk.get("css").and_then(|c| c.as_array()).into_iter().flatten() {
            if let Some(file) = css.as_str()
                && !out.iter().any(|f| f == file)
            {
                out.push(file.to_string());
            }
        }
    }
    let mut out = Vec::new();
    walk(manifest, entry, &mut BTreeSet::new(), &mut out);
    out
}

/// The inline `<script>…</script>` that sets the theme (`vci-theme`), as the page has it.
#[must_use]
pub fn theme_script(html: &str) -> Option<&str> {
    let mut from = 0;
    while let Some(open) = html[from..].find("<script>").map(|i| from + i) {
        let close = open + html[open..].find("</script>")? + "</script>".len();
        if html[open..close].contains("vci-theme") {
            return Some(&html[open..close]);
        }
        from = close;
    }
    None
}

/// The tags for a template's `<head>`: the theme script, then a `<link>` for each stylesheet.
#[must_use]
pub fn tags(manifest: &serde_json::Value, index_html: &str) -> String {
    let links = stylesheets(manifest, "index.html")
        .iter()
        .map(|f| format!("<link rel=\"stylesheet\" crossorigin href=\"/{f}\">"))
        .collect::<String>();
    format!("{}{links}", theme_script(index_html).unwrap_or_default())
}

/// Reads the built frontend's manifest and page under `public/` (after `super::security::check` has read the page).
/// Without a build (the crate's own tests), templates get nothing and the page shows unstyled.
pub fn load(config: &laravel::config::Config) {
    let manifest = std::fs::read_to_string(config.app.public_path(".vite/manifest.json"))
        .ok()
        .and_then(|m| serde_json::from_str(&m).ok());
    let (Some(manifest), Some(index)) = (manifest, super::security::index_html()) else {
        tracing::warn!("no built frontend under public/: server-rendered pages show without the app's stylesheet");
        return;
    };
    let _ = HEAD.set(tags(&manifest, index));
}

/// The template function `app_head()`.
pub fn register(env: &mut laravel::view::minijinja::Environment<'static>) {
    env.add_function("app_head", || {
        laravel::view::minijinja::Value::from_safe_string(HEAD.get().cloned().unwrap_or_default())
    });
}
