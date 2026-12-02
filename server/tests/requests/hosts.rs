//! Routing by hostname (src/hosts.rs, `settings.hosts` in config/test.yaml): each host serves only its own paths, and
//! anything else is a 404.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::app::App;

const SITE: &str = "visualci.test";
const APP: &str = "app.visualci.test";
const API: &str = "api.visualci.test";
const MCP: &str = "mcp.visualci.test";

#[tokio::test]
#[serial]
async fn the_site_serves_nothing_but_the_site() {
    request::<App, _, _>(|request, _ctx| async move {
        for path in
            ["/api/v1/builds/x", "/api/ui/me", "/auth/github", "/auth/github/callback", "/account", "/docspring/pdfs"]
        {
            let response = request.get(path).add_header("host", SITE).await;
            assert_eq!(response.status_code(), 404, "{path}");
            assert!(response.maybe_header("location").is_none(), "{path}");
        }
        // A token doesn't change that.
        let mcp = request
            .post("/mcp")
            .add_header("host", SITE)
            .add_header("authorization", "Bearer vcu_x")
            .add_header("accept", "application/json, text/event-stream")
            .json(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .await;
        assert_eq!(mcp.status_code(), 404);
        let webhook = request.post("/webhooks/stripe").add_header("host", SITE).text("{}").await;
        assert_eq!(webhook.status_code(), 404);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn each_host_serves_its_own_paths_and_404s_the_rest() {
    request::<App, _, _>(|request, _ctx| async move {
        let mcp = request
            .post("/mcp")
            .add_header("host", MCP)
            .add_header("authorization", "Bearer vcu_wrong")
            .add_header("accept", "application/json, text/event-stream")
            .json(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .await;
        assert_eq!(mcp.status_code(), 401);
        assert_eq!(request.get("/").add_header("host", MCP).await.status_code(), 404);
        assert_eq!(request.get("/api/v1/builds/x").add_header("host", MCP).await.status_code(), 404);

        assert_eq!(request.get("/api/v1/builds/x").add_header("host", API).await.status_code(), 401);
        assert_eq!(request.get("/").add_header("host", API).await.status_code(), 404);
        assert_eq!(request.get("/api/ui/me").add_header("host", API).await.status_code(), 404);
        assert_eq!(request.get("/_health").add_header("host", API).await.status_code(), 200);
        // Stripe doesn't follow redirects: its webhook is answered on the API host (unsigned, so rejected, not 404'd
        // by the routing).
        let webhook = request.post("/webhooks/stripe").add_header("host", API).text("{}").await;
        assert!(!webhook.status_code().is_redirection());

        assert_eq!(request.get("/api/ui/me").add_header("host", APP).await.status_code(), 401);
        for path in ["/docs/", "/llms.txt", "/install.sh", "/api/v1/builds/x", "/mcp", "/webhooks/stripe"] {
            let response = request.get(path).add_header("host", APP).await;
            assert_eq!(response.status_code(), 404, "{path}");
        }

        // Any other host (the pods' probes, the renderers' web.visualci.svc, a dev server) gets every path.
        let local = request.get("/api/ui/me").add_header("host", "web.visualci.svc:5150").await;
        assert_eq!(local.status_code(), 401);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_apps_home_page_sends_visitors_without_a_session_to_the_landing_page() {
    request::<App, _, _>(|request, _ctx| async move {
        let signed_out = request.get("/").add_header("host", APP).await;
        assert_eq!(signed_out.status_code(), 307);
        assert_eq!(signed_out.header("location").to_str().unwrap(), "https://visualci.test/");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_app_serves_its_page_at_home_for_a_session() {
    request::<App, _, _>(|request, _ctx| async move {
        let home = request.get("/").add_header("host", APP).add_header("cookie", "vci_session=x").await;
        // The page itself is the static app shell, which the test config doesn't serve: what matters is that the app
        // host neither redirects a session to the landing page nor answers with its "nothing here" page.
        assert!(home.maybe_header("location").is_none());
        assert!(!home.text().contains("There's nothing here"), "{}", home.text());
    })
    .await;
}

/// Every response carries the security headers: `nosniff`, no framing, a referrer policy and a Content-Security-Policy
/// that runs only VisualCI's own scripts, on any host and any status; and nothing says what the server runs on.
#[tokio::test]
#[serial]
async fn every_response_has_the_security_headers() {
    request::<App, _, _>(|request, _ctx| async move {
        for (host, path) in [(APP, "/api/ui/me"), (API, "/status"), (SITE, "/account"), (MCP, "/nope")] {
            let r = request.get(path).add_header("host", host).await;
            assert_eq!(r.header("x-content-type-options"), "nosniff", "{host}{path}");
            assert_eq!(r.header("x-frame-options"), "DENY", "{host}{path}");
            assert_eq!(r.header("referrer-policy"), "strict-origin-when-cross-origin", "{host}{path}");
            let csp = r.header("content-security-policy").to_str().unwrap().to_string();
            assert!(csp.contains("script-src 'self'") && csp.contains("frame-ancestors 'none'"), "{host}{path}: {csp}");
            assert!(r.maybe_header("x-powered-by").is_none(), "{host}{path}");
            // Images from the bucket the browser is sent to: here the endpoint itself (no public endpoint is set).
            let bucket = std::env::var("S3_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:59000".into());
            assert!(csp.contains(&format!("https: {bucket};")), "{host}{path}: {csp}");
            assert!(r.maybe_header("cross-origin-resource-policy").is_none(), "{host}{path}");
            assert!(r.maybe_header("access-control-allow-origin").is_none(), "{host}{path}");
        }
    })
    .await;
}

/// The public gallery is for other sites: any origin may read its responses (canvas use, `fetch`) and embed them, even
/// on a site with cross-origin isolation (COEP `require-corp`), whatever the answer. Its images' own tests check a 200.
#[tokio::test]
#[serial]
async fn the_gallery_may_be_used_from_any_site() {
    request::<App, _, _>(|request, _ctx| async move {
        for path in ["/g/nobody/nothing.json", "/g/nobody/nothing/web/home.png"] {
            let r = request.get(path).add_header("host", APP).await;
            assert_eq!(r.status_code(), 404, "{path}");
            assert_eq!(r.header("cross-origin-resource-policy"), "cross-origin", "{path}");
            assert_eq!(r.header("access-control-allow-origin"), "*", "{path}");
            assert_eq!(r.header("x-content-type-options"), "nosniff", "{path}");
        }
    })
    .await;
}
