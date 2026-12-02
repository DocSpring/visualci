//! The React app's pages: any page path gets public/index.html; a missing file, an API path, or a POST doesn't.

use laravel::testing::prelude::*;

#[laravel::test]
async fn client_side_routes_get_the_app(app: Application) {
    let index = laravel::config().app.public_path("index.html");
    std::fs::create_dir_all(index.parent().unwrap()).unwrap();
    let had = std::fs::read_to_string(&index).ok();
    if had.is_none() {
        std::fs::write(&index, "<!doctype html><title>VisualCI</title><script>theme()</script>").unwrap();
    }
    app.get("/docspring/billing")
        .await
        .assert_ok()
        .assert_see("<title>VisualCI</title>")
        .assert_header("cache-control", "no-cache");
    app.get("/logo.png").await.assert_status(404);
    app.get("/api/ui/nothing-here")
        .header("accept", "application/json")
        .await
        .assert_status(404)
        .assert_header_contains("content-type", "application/json");
    app.post("/docspring/billing").header("sec-fetch-site", "same-origin").await.assert_status(404);
    if had.is_none() {
        std::fs::remove_file(&index).unwrap();
    }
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
    let index = laravel::config().app.public_path("index.html");
    std::fs::create_dir_all(index.parent().unwrap()).unwrap();
    let had = std::fs::read_to_string(&index).ok();
    if had.is_none() {
        std::fs::write(&index, "<!doctype html><title>VisualCI</title><script>theme()</script>").unwrap();
    }
    app.get("/acme").header("host", "app.visualci.test").await.assert_ok().assert_header("cache-control", "no-cache");
    app.get("/mcp/unknown").header("host", "mcp.visualci.test").await.assert_status(404);
    app.get("/webhooks/unknown").header("host", "api.visualci.test").await.assert_status(404);
    if had.is_none() {
        std::fs::remove_file(&index).unwrap();
    }
}
