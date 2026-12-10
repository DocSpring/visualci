//! Embeds `visualci review`'s screens: frontend/dist-local, which `pnpm build:local` in frontend/ writes (or the folder
//! `VISUALCI_UI_DIR` names). Only the page, its assets and its icon go in. A build without that folder (the crates'
//! tests, a CLI built without the frontend) embeds nothing, and `visualci review` says its screens are missing, unless
//! `VISUALCI_REQUIRE_UI` is set (releases, CI's journeys): then the build fails. It also hashes the page's inline
//! scripts (the theme script), so the page's Content-Security-Policy allows them and no other inline script. And it
//! embeds `visualci report`'s script and stylesheet, which the same command builds into dist-local/report/assets.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// The contents of each inline `<script>` (one without `src`) in the page.
fn inline_scripts(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<script") {
        let after = &rest[start..];
        let Some(open_end) = after.find('>') else { break };
        let Some(close) = after.find("</script>") else { break };
        if !after[..open_end].contains("src=") && open_end < close {
            out.push(&after[open_end + 1..close]);
        }
        rest = &after[close + "</script>".len()..];
    }
    out
}

fn main() {
    println!("cargo:rerun-if-env-changed=VISUALCI_UI_DIR");
    println!("cargo:rerun-if-env-changed=VISUALCI_REQUIRE_UI");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let dir =
        std::env::var_os("VISUALCI_UI_DIR").map_or_else(|| manifest.join("../../frontend/dist-local"), PathBuf::from);
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files = Vec::new();
    // Releases and CI's journeys set VISUALCI_REQUIRE_UI: a CLI people download always has its screens
    assert!(
        std::env::var_os("VISUALCI_REQUIRE_UI").is_none() || dir.join("local.html").is_file(),
        "VISUALCI_REQUIRE_UI is set, but {} has no local.html: run `pnpm build:local` in frontend/ first",
        dir.display()
    );
    if dir.join("local.html").is_file() {
        files.push(dir.join("local.html"));
        files.push(dir.join("favicon.svg"));
        walk(&dir.join("assets"), &mut files);
    }
    let mut code = String::from("/// `visualci review`'s screens, by path.\npub static FILES: &[(&str, &[u8])] = &[\n");
    for file in files.iter().filter(|f| f.is_file()) {
        let rel = file.strip_prefix(&dir).expect("under the folder");
        let name: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let _ = writeln!(code, "    ({:?}, include_bytes!({:?})),", name.join("/"), file.display().to_string());
    }
    code.push_str("];\n");
    // CSP's 'sha256-<base64>' for each inline script in the page
    let html = std::fs::read_to_string(dir.join("local.html")).unwrap_or_default();
    let hashes: Vec<String> = inline_scripts(&html)
        .into_iter()
        .map(|script| {
            use base64::Engine as _;
            use sha2::Digest as _;
            format!("'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(script)))
        })
        .collect();
    let _ = writeln!(
        code,
        "/// The page's inline scripts, as CSP hashes.\npub const SCRIPT_HASHES: &str = {:?};",
        hashes.join(" ")
    );
    // `visualci report`: its one script and one stylesheet (empty when the folder isn't there)
    let mut report = Vec::new();
    walk(&dir.join("report/assets"), &mut report);
    for (name, ext) in [("REPORT_JS", "js"), ("REPORT_CSS", "css")] {
        let file = report.iter().find(|f| f.extension().is_some_and(|e| e == ext));
        assert!(
            std::env::var_os("VISUALCI_REQUIRE_UI").is_none() || file.is_some(),
            "VISUALCI_REQUIRE_UI is set, but {} has no report/assets/*.{ext}: run `pnpm build:local` in frontend/",
            dir.display()
        );
        let value =
            file.map_or_else(|| "&[]".to_string(), |f| format!("include_bytes!({:?})", f.display().to_string()));
        let _ = writeln!(code, "/// `visualci report`'s {ext}.\npub static {name}: &[u8] = {value};");
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("ui.rs");
    std::fs::write(out, code).expect("writing ui.rs");
}
