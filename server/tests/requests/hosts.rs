//! Routing by hostname (src/hosts.rs, `settings.hosts` in config/test.yaml): each path lives on one host, the others
//! 308 there, and token-carrying API and MCP requests to the site are still served for old CLIs and MCP configs.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::app::App;

const SITE: &str = "visualci.test";
const APP: &str = "app.visualci.test";
const API: &str = "api.visualci.test";
const MCP: &str = "mcp.visualci.test";

fn location(response: &axum_test::TestResponse) -> String {
    response.header("location").to_str().unwrap().to_string()
}

#[tokio::test]
#[serial]
async fn the_site_redirects_app_api_and_mcp_paths() {
    request::<App, _, _>(|request, _ctx| async move {
        let api = request.get("/api/v1/builds/x?a=1").add_header("host", SITE).await;
        assert_eq!(api.status_code(), 308);
        assert_eq!(location(&api), "https://api.visualci.test/api/v1/builds/x?a=1");

        let mcp = request.post("/mcp").add_header("host", SITE).await;
        assert_eq!(mcp.status_code(), 308);
        assert_eq!(location(&mcp), "https://mcp.visualci.test/mcp");

        let callback = request.get("/auth/github/callback?code=c&state=s").add_header("host", SITE).await;
        assert_eq!(callback.status_code(), 308);
        assert_eq!(location(&callback), "https://app.visualci.test/auth/github/callback?code=c&state=s");

        let org = request.get("/docspring/pdfs/builds/2").add_header("host", SITE).await;
        assert_eq!(org.status_code(), 308);
        assert_eq!(location(&org), "https://app.visualci.test/docspring/pdfs/builds/2");

        let ui = request.get("/api/ui/me").add_header("host", SITE).await;
        assert_eq!(ui.status_code(), 308);
        assert_eq!(location(&ui), "https://app.visualci.test/api/ui/me");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_site_still_serves_api_and_mcp_requests_that_carry_a_token() {
    request::<App, _, _>(|request, _ctx| async move {
        // Served, not redirected: the bad token is rejected by the API and the MCP server themselves.
        let api = request
            .post("/api/v1/builds")
            .add_header("host", SITE)
            .add_header("authorization", "Bearer vci_wrong")
            .json(&serde_json::json!({}))
            .await;
        assert_ne!(api.status_code(), 308);
        assert!(api.maybe_header("location").is_none());

        let mcp = request
            .post("/mcp")
            .add_header("host", SITE)
            .add_header("authorization", "Bearer vcu_wrong")
            .add_header("accept", "application/json, text/event-stream")
            .json(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .await;
        assert_eq!(mcp.status_code(), 401);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn each_host_serves_its_own_paths() {
    request::<App, _, _>(|request, _ctx| async move {
        let mcp = request
            .post("/mcp")
            .add_header("host", MCP)
            .add_header("authorization", "Bearer vcu_wrong")
            .add_header("accept", "application/json, text/event-stream")
            .json(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .await;
        assert_eq!(mcp.status_code(), 401);

        let api = request.get("/api/v1/builds/x").add_header("host", API).await;
        assert_eq!(api.status_code(), 401);

        let ui = request.get("/api/ui/me").add_header("host", APP).await;
        assert_eq!(ui.status_code(), 401);

        let health = request.get("/_health").add_header("host", API).await;
        assert_eq!(health.status_code(), 200);

        // Any other host (localhost, the renderers' web.visualci.svc) gets every path.
        let local = request.get("/api/ui/me").add_header("host", "web.visualci.svc:5150").await;
        assert_eq!(local.status_code(), 401);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn other_hosts_send_site_paths_to_the_site() {
    request::<App, _, _>(|request, _ctx| async move {
        let docs = request.get("/docs/agents/").add_header("host", APP).await;
        assert_eq!(docs.status_code(), 308);
        assert_eq!(location(&docs), "https://visualci.test/docs/agents/");

        let install = request.get("/install.sh").add_header("host", API).await;
        assert_eq!(install.status_code(), 308);
        assert_eq!(location(&install), "https://visualci.test/install.sh");

        let root = request.get("/").add_header("host", MCP).await;
        assert_eq!(root.status_code(), 308);
        assert_eq!(location(&root), "https://visualci.test/");

        let api_from_app = request.get("/api/v1/builds/x").add_header("host", APP).await;
        assert_eq!(location(&api_from_app), "https://api.visualci.test/api/v1/builds/x");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn home_pages_follow_the_session_cookie() {
    request::<App, _, _>(|request, _ctx| async move {
        let signed_out = request.get("/").add_header("host", APP).await;
        assert_eq!(signed_out.status_code(), 307);
        assert_eq!(location(&signed_out), "https://visualci.test/");

        // An old session cookie on the site is cleared, and its owner sent to the app.
        let old = request.get("/").add_header("host", SITE).add_header("cookie", "vci_session=x").await;
        assert_eq!(old.status_code(), 307);
        assert_eq!(location(&old), "https://app.visualci.test/");
        let cleared = old.header("set-cookie").to_str().unwrap().to_string();
        assert!(cleared.starts_with("vci_session=;"), "{cleared}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn stripes_webhook_is_served_on_the_api_and_the_site() {
    // Stripe doesn't follow redirects: its POST must be answered where it lands. Unsigned, so the handler rejects it.
    request::<App, _, _>(|request, _ctx| async move {
        for host in [API, SITE] {
            let response = request.post("/webhooks/stripe").add_header("host", host).text("{}").await;
            assert!(!response.status_code().is_redirection(), "{host}: {}", response.status_code());
            assert!(response.maybe_header("location").is_none(), "{host}");
        }
    })
    .await;
}
