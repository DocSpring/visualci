//! Routing by hostname: with the four hosts configured, each serves only its own paths.

use laravel::testing::prelude::*;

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

#[laravel::test(app = hosts)]
async fn each_host_serves_only_its_own_paths(app: Application) {
    app.get("/api/v1/version").header("host", "api.visualci.test").await.assert_ok();
    app.get("/api/v1/version").header("host", "app.visualci.test").await.assert_status(404).assert_see("nothing here");
    app.get("/auth/session").header("host", "api.visualci.test").await.assert_status(404);
    app.get("/auth/session").header("host", "app.visualci.test").await.assert_ok();
    app.get("/up").header("host", "mcp.visualci.test").await.assert_ok();
    // The app's front page sends a visitor without a session to the landing page
    app.get("/").header("host", "app.visualci.test").await.assert_redirect_to("https://visualci.test/");
    // Any other host (a pod's own address) gets every path
    app.get("/api/v1/version").header("host", "10.0.0.7").await.assert_ok();
}

#[laravel::test(app = hosts)]
async fn every_response_carries_the_security_headers(app: Application) {
    let response = app.get("/api/v1/version").header("host", "api.visualci.test").await;
    response
        .assert_ok()
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("x-frame-options", "DENY")
        .assert_header("referrer-policy", "strict-origin-when-cross-origin")
        .assert_header_contains("content-security-policy", "frame-ancestors 'none'");
    // A 404 from the host check too
    app.get("/mcp")
        .header("host", "app.visualci.test")
        .await
        .assert_status(404)
        .assert_header("x-frame-options", "DENY");
}
