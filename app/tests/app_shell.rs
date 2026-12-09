//! The React app's pages: any page path gets public/index.html (in tests, the committed stand-in); a missing file, an
//! API path, or a POST doesn't.

use laravel::testing::prelude::*;

#[laravel::test]
async fn client_side_routes_get_the_app(app: Application) {
    app.get("/docspring/billing")
        .await
        .assert_ok()
        .assert_see("<title>VisualCI</title>")
        .assert_header("cache-control", "no-cache")
        // The service worker keeps a copy of a page marked as the shell, for its path's first segment (sc-11292)
        .assert_header("x-visualci-shell", "1");
    app.get("/logo.png").await.assert_status(404);
    // Sign-in, OAuth and the API never are the shell
    app.get("/api/ui/me").header("accept", "application/json").await.assert_header_missing("x-visualci-shell");
    // The service worker itself is checked on every navigation, so a fix or its kill switch reaches browsers at once,
    // never cached for hours like the other public files
    app.get("/sw.js").await.assert_ok().assert_header("cache-control", "no-cache");
    app.get("/api/ui/nothing-here")
        .header("accept", "application/json")
        .await
        .assert_status(404)
        .assert_header_contains("content-type", "application/json");
    app.post("/docspring/billing").header("sec-fetch-site", "same-origin").await.assert_status(404);
}

fn hosts() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_SITE_URL", "https://visualci.test"),
            ("VISUALCI_APP_URL", "https://app.visualci.test"),
            ("VISUALCI_API_URL", "https://api.visualci.test"),
            ("VISUALCI_MCP_URL", "https://mcp.visualci.test"),
        ])
        .create()
}

/// Only the app host serves the app; another host's unknown paths are a 404, and every page is checked again.
#[laravel::test(app = hosts)]
async fn only_the_app_host_serves_the_app(app: Application) {
    app.get("/acme").header("host", "app.visualci.test").await.assert_ok().assert_header("cache-control", "no-cache");
    // Signed out, an app page is the same shell, which the service worker may keep: the app's own /me read then
    // finds no one and goes to sign-in. `/` sends a stranger to the site instead, so it's never the shell (sc-11292).
    app.get("/acme/web/builds/7")
        .header("host", "app.visualci.test")
        .await
        .assert_ok()
        .assert_header("x-visualci-shell", "1");
    app.get("/").header("host", "app.visualci.test").await.assert_status(307).assert_header_missing("x-visualci-shell");
    app.get("/mcp/unknown").header("host", "mcp.visualci.test").await.assert_status(404);
    app.get("/webhooks/unknown").header("host", "api.visualci.test").await.assert_status(404);
}

/// The service worker never learns the server's own first path segments (`SERVER` in frontend/public/sw.js), so a
/// sign-in callback or an API page is never answered from its copy of the shell. A new server route under a segment
/// that isn't listed fails here: add the segment to `SERVER` (sc-11292).
#[laravel::test]
async fn the_service_worker_knows_every_server_segment(app: Application) {
    let worker = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../frontend/public/sw.js")).unwrap();
    let list = worker.split("const SERVER = [").nth(1).and_then(|s| s.split(']').next()).expect("sw.js has SERVER");
    let listed: Vec<&str> = list.split(',').map(|s| s.trim().trim_matches('\'')).filter(|s| !s.is_empty()).collect();
    let mut missing: Vec<String> = app
        .routes()
        .iter()
        .filter(|r| r.methods.iter().any(|m| m == "GET" || m == "ANY"))
        .filter_map(|r| r.uri.trim_start_matches('/').split('/').next().map(str::to_string))
        .filter(|s| !s.is_empty() && !s.starts_with('{') && !listed.contains(&s.as_str()))
        .collect();
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "server routes under segments sw.js's SERVER doesn't list: {missing:?}");
}
