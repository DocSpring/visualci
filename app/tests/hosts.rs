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
    // The app's front page sends a visitor without a session to sign in, never to the site
    app.get("/").header("host", "app.visualci.test").await.assert_redirect_to("/login");
    // Encoded, doubled or upper-case paths can't reach the API through the app host
    for odd in ["/%61pi/v1/version", "//api/v1/version", "/API/v1/version"] {
        app.get(odd).header("host", "app.visualci.test").await.assert_status(404);
    }
    // Outside production, any other host (a dev server's address) gets every path
    app.get("/api/v1/version").header("host", "10.0.0.7").await.assert_ok();
}

/// The app in production, without the test database (nothing here needs it, and tests only refresh one in testing).
fn in_production() -> laravel::foundation::ApplicationBuilder {
    in_production_with_no_sign_ups_setting().with_env("VISUALCI_WAITLIST", "true")
}

fn in_production_with_no_sign_ups_setting() -> laravel::foundation::ApplicationBuilder {
    app::configure().for_testing(env!("CARGO_MANIFEST_DIR")).with_envs([
        ("APP_ENV", "production"),
        ("SESSION_DRIVER", "memory"),
        ("CACHE_STORE", "memory"),
        ("QUEUE_CONNECTION", "sync"),
        ("DB_CONNECTION", "pgsql"),
        ("DATABASE_URL", app::testing::database_url().as_str()),
        ("VISUALCI_S3_ENDPOINT", app::testing::s3_endpoint().as_str()),
        ("VISUALCI_S3_BUCKET", "visualci-test"),
        ("VISUALCI_S3_ACCESS_KEY_ID", "visualci"),
        ("VISUALCI_S3_SECRET_ACCESS_KEY", "visualci-dev-secret"),
        ("VISUALCI_RENDERER_TOKEN", "renderer-test-token"),
        ("VISUALCI_RENDERER_VERSION", "1"),
        ("GITHUB_CLIENT_ID", "Iv1.test"),
        ("GITHUB_CLIENT_SECRET", "github-test-secret"),
        ("VISUALCI_GITHUB_APP_ID", "1"),
        ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", "dGVzdA=="),
        ("VISUALCI_GITHUB_WEBHOOK_SECRET", "github-webhook-test-secret"),
        ("VISUALCI_STRIPE_SECRET_KEY", "rk_live_test"),
        ("VISUALCI_STRIPE_WEBHOOK_SECRET", "whsec_test"),
        ("VISUALCI_POSTMARK_SERVER_TOKEN", "postmark-test-token"),
    ])
}

fn production() -> Application {
    in_production()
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

#[tokio::test(flavor = "multi_thread")]
async fn in_production_an_unknown_host_reaches_only_health_and_the_renderers() {
    let app = production();
    app.boot().await.expect("it boots");
    app.get("/up").header("host", "10.0.0.7").await.assert_ok();
    for path in ["/api/v1/version", "/auth/session", "/mcp", "/", "/%61pi/v1/version"] {
        app.get(path).header("host", "10.0.0.7").await.assert_status(404);
    }
    app.get("/api/v1/version").header("host", "api.visualci.test").await.assert_ok();
}

fn misconfigured() -> laravel::foundation::ApplicationBuilder {
    in_production().with_envs([
        ("VISUALCI_SITE_URL", "https://visualci.test"),
        ("VISUALCI_APP_URL", "app.visualci.test"),
        ("VISUALCI_API_URL", "https://api.visualci.test"),
        ("VISUALCI_MCP_URL", "https://mcp.visualci.test"),
    ])
}

#[tokio::test]
async fn production_doesnt_boot_with_a_host_url_that_names_no_host() {
    let app = misconfigured().create();
    let booted = app.boot().await;
    assert!(booted.is_err(), "a bare app.visualci.test would route nothing to the app");
}

/// Production says whether sign-ups are open: without VISUALCI_WAITLIST it refuses to boot, so a dropped setting is
/// caught at deploy time instead of opening sign-ups (3 Dec 2026).
#[tokio::test]
async fn production_doesnt_boot_without_saying_whether_sign_ups_are_open() {
    let error = in_production_with_no_sign_ups_setting().create().boot().await.expect_err("no VISUALCI_WAITLIST");
    assert!(error.to_string().contains("VISUALCI_WAITLIST is required in production, but isn't set"), "{error}");
    in_production_with_no_sign_ups_setting()
        .with_env("VISUALCI_WAITLIST", "false")
        .create()
        .boot()
        .await
        .expect("open, explicitly");
}

/// Every host is trusted (Laravel's TrustHosts would refuse the API and MCP hosts), so nothing may build a URL from a
/// forged Host header: in production such a request reaches nothing that builds one (sign-in's callback, OAuth
/// metadata, the device code, redirects), and nothing it gets back names the forged host.
#[tokio::test(flavor = "multi_thread")]
async fn a_forged_host_gets_no_url_with_its_name() {
    let app = production();
    app.boot().await.expect("it boots");
    let paths = [
        "/",
        "/up",
        "/auth/github",
        "/auth/github/callback",
        "/auth/session",
        "/login",
        "/oauth/authorize?client_id=x&response_type=code",
        "/.well-known/oauth-authorization-server",
        "/.well-known/oauth-protected-resource/mcp",
        "/api/v1/version",
        "/account",
    ];
    for path in paths {
        let response = app.get(path).header("host", "evil.example").await;
        let headers = format!("{:?}", response.headers());
        assert!(!headers.contains("evil.example"), "{path}: {headers}");
        assert!(!response.text().contains("evil.example"), "{path}");
        if path != "/up" {
            response.assert_status(404);
        }
    }
    let device = app.post("/api/v1/device/code").header("host", "evil.example").json(json!({})).await;
    device.assert_status(404);
}

/// A self-hosted VisualCI on one host: none of the four URLs set, so it boots, and any Host gets every path.
#[tokio::test(flavor = "multi_thread")]
async fn one_host_serves_everything_in_production() {
    let app = in_production().with_env("APP_URL", "https://visualci.example.com").create();
    app.boot().await.expect("it boots on one host");
    app.get("/api/v1/version").header("host", "visualci.example.com").await.assert_ok();
    app.get("/auth/session").header("host", "10.0.0.7").await.assert_ok();
}

#[tokio::test]
async fn production_doesnt_boot_with_only_some_host_urls() {
    let app = in_production()
        .with_envs([
            ("VISUALCI_APP_URL", "https://app.visualci.test"),
            ("VISUALCI_API_URL", "https://api.visualci.test"),
        ])
        .create();
    assert!(app.boot().await.is_err(), "the site's and MCP's paths would be on every host");
}

#[laravel::test(app = hosts)]
async fn every_response_carries_the_security_headers(app: Application) {
    let response = app.get("/api/v1/version").header("host", "api.visualci.test").await;
    response
        .assert_ok()
        .assert_header("x-content-type-options", "nosniff")
        .assert_header("x-frame-options", "DENY")
        .assert_header("referrer-policy", "strict-origin-when-cross-origin")
        .assert_header_contains("content-security-policy", "frame-ancestors 'none'")
        .assert_header_missing("x-robots-tag");
    // The app's pages stay out of search; its JSON doesn't need saying
    app.get("/login").header("host", "app.visualci.test").await.assert_ok().assert_header("x-robots-tag", "noindex");
    // A 404 from the host check too
    app.get("/mcp")
        .header("host", "app.visualci.test")
        .await
        .assert_status(404)
        .assert_header("x-frame-options", "DENY");
}

/// The development sign-in can't exist in production: production won't boot with VISUALCI_DEV_LOGIN on, and without it the
/// route isn't there (a 405: only GET /auth/{forge} matches the path) and the providers don't offer it.
#[tokio::test(flavor = "multi_thread")]
async fn production_has_no_development_sign_in() {
    let hosts = [
        ("VISUALCI_SITE_URL", "https://visualci.test"),
        ("VISUALCI_APP_URL", "https://app.visualci.test"),
        ("VISUALCI_API_URL", "https://api.visualci.test"),
        ("VISUALCI_MCP_URL", "https://mcp.visualci.test"),
        ("OAUTH_ISSUER", "https://mcp.visualci.test"),
        ("OAUTH_AUTHORIZATION_ENDPOINT", "https://app.visualci.test/oauth/authorize"),
    ];
    let flagged = in_production().with_envs(hosts).with_env("VISUALCI_DEV_LOGIN", "true").create();
    let refused = flagged.boot().await.expect_err("production doesn't boot with VISUALCI_DEV_LOGIN on");
    assert!(format!("{refused:?}").contains("VISUALCI_DEV_LOGIN"), "{refused:?}");
    // A misspelt environment counts as production: the development sign-in runs only in local and testing
    let misspelt =
        in_production().with_envs(hosts).with_env("APP_ENV", "prod").with_env("VISUALCI_DEV_LOGIN", "true").create();
    let refused = misspelt.boot().await.expect_err("APP_ENV=prod doesn't boot with VISUALCI_DEV_LOGIN on");
    assert!(format!("{refused:?}").contains("APP_ENV=prod"), "{refused:?}");

    let app = in_production().with_envs(hosts).create();
    app.boot().await.expect("it boots");
    let host = "app.visualci.test";
    app.get("/auth/providers").header("host", host).await.assert_ok().assert_json_path("dev_login", false);
    app.post("/auth/dev-login")
        .header("host", host)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "email": "owner@visualci.test" }))
        .await
        // No such route: only the sign-in start, GET /auth/{forge}, matches the path
        .assert_status(405);
}

#[tokio::test(flavor = "multi_thread")]
async fn production_needs_github_stripe_and_email_configured() {
    let hosts = [
        ("VISUALCI_SITE_URL", "https://visualci.test"),
        ("VISUALCI_APP_URL", "https://app.visualci.test"),
        ("VISUALCI_API_URL", "https://api.visualci.test"),
        ("VISUALCI_MCP_URL", "https://mcp.visualci.test"),
        ("OAUTH_ISSUER", "https://mcp.visualci.test"),
        ("OAUTH_AUTHORIZATION_ENDPOINT", "https://app.visualci.test/oauth/authorize"),
    ];
    // The cutover's mistake: the GitHub settings empty, as an optional secret key that doesn't exist leaves them.
    // Production doesn't start, and lists every setting it needs at once (app/src/config.rs).
    let unset =
        in_production().with_envs(hosts).with_envs([("GITHUB_CLIENT_ID", ""), ("VISUALCI_GITHUB_WEBHOOK_SECRET", "")]);
    let message = unset.create().boot().await.expect_err("production doesn't start without GitHub").to_string();
    assert!(message.contains("GITHUB_CLIENT_ID is required in production, but isn't set"), "{message}");
    assert!(message.contains("VISUALCI_GITHUB_WEBHOOK_SECRET is required in production, but isn't set"), "{message}");

    // Stripe, Postmark and the waitlist the same way
    for name in [
        "VISUALCI_STRIPE_SECRET_KEY",
        "VISUALCI_STRIPE_WEBHOOK_SECRET",
        "VISUALCI_POSTMARK_SERVER_TOKEN",
        "VISUALCI_GITHUB_APP_ID",
        "VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64",
        "GITHUB_CLIENT_SECRET",
    ] {
        let refused = in_production().with_envs(hosts).with_env(name, "").create().boot().await;
        let message = refused.expect_err("production doesn't start without it").to_string();
        assert!(message.contains(&format!("{name} is required in production")), "{name}: {message}");
    }
    // A self-hosted server needs neither payments nor email (sc-12363), but everything else still
    let self_hosted = in_production().with_envs(hosts).with_env("VISUALCI_SELF_HOSTED", "true").with_envs([
        ("VISUALCI_STRIPE_SECRET_KEY", ""),
        ("VISUALCI_STRIPE_WEBHOOK_SECRET", ""),
        ("VISUALCI_POSTMARK_SERVER_TOKEN", ""),
    ]);
    self_hosted.create().boot().await.expect("a self-hosted server starts without Stripe and Postmark");
    let without_github = in_production().with_envs(hosts).with_envs([
        ("VISUALCI_SELF_HOSTED", "true"),
        ("VISUALCI_STRIPE_SECRET_KEY", ""),
        ("GITHUB_CLIENT_ID", ""),
    ]);
    let message = without_github.create().boot().await.expect_err("GitHub is still needed").to_string();
    assert!(message.contains("GITHUB_CLIENT_ID is required in production"), "{message}");
    assert!(!message.contains("VISUALCI_STRIPE_SECRET_KEY"), "{message}");

    // ...but never on visualci.com's own deployment, where it would turn billing off for every customer
    let on_visualci_com = in_production().with_envs([
        ("VISUALCI_SITE_URL", "https://visualci.com"),
        ("VISUALCI_APP_URL", "https://app.visualci.com"),
        ("VISUALCI_API_URL", "https://api.visualci.com"),
        ("VISUALCI_MCP_URL", "https://mcp.visualci.com"),
        ("OAUTH_ISSUER", "https://mcp.visualci.com"),
        ("OAUTH_AUTHORIZATION_ENDPOINT", "https://app.visualci.com/oauth/authorize"),
        ("VISUALCI_SELF_HOSTED", "true"),
    ]);
    let message = on_visualci_com.create().boot().await.expect_err("refused on visualci.com").to_string();
    assert!(message.contains("VISUALCI_SELF_HOSTED is set on visualci.com's own deployment"), "{message}");

    // Outside production they're optional
    let testing = app::testing::configure().with_envs([("VISUALCI_STRIPE_SECRET_KEY", "")]).create();
    testing.boot().await.expect("testing starts without Stripe");

    let app = in_production().with_envs(hosts).create();
    app.boot().await.expect("it boots with all five");
    app.get("/auth/providers")
        .header("host", "app.visualci.test")
        .await
        .assert_ok()
        .assert_json_path("forges.0", "github");
}
