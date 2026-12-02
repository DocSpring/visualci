//! MCP clients connect with every host configured: the MCP host is the issuer (metadata, registration, tokens) and
//! the consent page is on the app host, where the session is. A production boot stops when the OAuth URLs don't match
//! the hosts.

use app::auth::oauth::check;
use app::http::hosts::HostUrls;
use laravel::testing::prelude::*;
use oauth_provider_laravel::OAuthConfig;

fn hosts() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_SITE_URL", "https://visualci.test"),
            ("VISUALCI_APP_URL", "https://app.visualci.test"),
            ("VISUALCI_API_URL", "https://api.visualci.test"),
            ("VISUALCI_MCP_URL", "https://mcp.visualci.test"),
            ("OAUTH_ISSUER", "https://mcp.visualci.test"),
            ("OAUTH_AUTHORIZATION_ENDPOINT", "https://app.visualci.test/oauth/authorize"),
        ])
        .create()
}

#[laravel::test(app = hosts)]
async fn mcp_clients_find_each_endpoint_on_its_own_host(app: Application) {
    let metadata = app.get("/.well-known/oauth-authorization-server").header("host", "mcp.visualci.test").await;
    metadata
        .assert_ok()
        .assert_json_path("issuer", "https://mcp.visualci.test")
        .assert_json_path("authorization_endpoint", "https://app.visualci.test/oauth/authorize")
        .assert_json_path("token_endpoint", "https://mcp.visualci.test/oauth/token");
    app.get("/.well-known/oauth-protected-resource/mcp")
        .header("host", "mcp.visualci.test")
        .await
        .assert_ok()
        .assert_json_path("resource", "https://mcp.visualci.test/mcp");
    let registered = app
        .post("/oauth/register")
        .header("host", "mcp.visualci.test")
        .json(json!({
            "client_name": "Test Client", "redirect_uris": ["http://127.0.0.1:33418/callback"],
            "token_endpoint_auth_method": "none",
        }))
        .await;
    registered.assert_status(201);
    let client_id = registered.json()["client_id"].as_str().unwrap().to_string();
    let authorize = format!(
        "/oauth/authorize?response_type=code&client_id={client_id}&redirect_uri=http%3A%2F%2F127.0.0.1%3A33418%2Fcallback\
         &code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&scope=mcp\
         &resource=https%3A%2F%2Fmcp.visualci.test%2Fmcp&state=s"
    );
    // On the app host, a signed-out person is sent to sign in first; the MCP host doesn't serve the page at all.
    let consent = app.get(&authorize).header("host", "app.visualci.test").await;
    assert!(consent.status().is_redirection(), "sign in first: {}", consent.status());
    app.get(&authorize).header("host", "mcp.visualci.test").await.assert_status(404);
}

fn config(issuer: &str, endpoint: &str) -> OAuthConfig {
    OAuthConfig {
        issuer: Some(issuer.into()),
        authorization_endpoint: Some(endpoint.into()),
        resources: Vec::new(),
        scopes: Vec::new(),
        service_name: None,
        token_prefix: None,
        dynamic_registration: true,
        metadata_documents: true,
        connection: None,
        allow_http: false,
    }
}

#[test]
fn production_stops_when_the_oauth_urls_miss_the_hosts() {
    let hosts = HostUrls {
        site: Some("https://visualci.test".into()),
        app: Some("https://app.visualci.test".into()),
        api: Some("https://api.visualci.test".into()),
        mcp: Some("https://mcp.visualci.test".into()),
        session_cookie: "visualci_session".into(),
    };
    let right = config("https://mcp.visualci.test", "https://app.visualci.test/oauth/authorize");
    assert!(check(&right, &hosts, true).is_ok());
    let on_app = config("https://app.visualci.test", "https://app.visualci.test/oauth/authorize");
    assert!(check(&on_app, &hosts, true).is_err());
    let consent_on_mcp = config("https://mcp.visualci.test", "https://mcp.visualci.test/oauth/authorize");
    assert!(check(&consent_on_mcp, &hosts, true).is_err());
    assert!(check(&consent_on_mcp, &hosts, false).is_ok(), "only logged outside production");
}
