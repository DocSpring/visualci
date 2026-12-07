//! The webhook redelivery job rides out a passing GitHub failure (7 Dec 2026, Sentry VISUALCI-PROD-SERVER-J: one timeout
//! of `GET /app/hook/deliveries` turned Gatus's 'Webhook redelivery' red). Its GitHub calls try a timeout, a failed
//! connection, a 429 or a 5xx again, and its heartbeat alerts only once two runs in a row have failed.

use app::heartbeat::{Heartbeat, push_after};
use laravel::http::client;
use laravel::testing::prelude::*;

const HEARTBEAT: &str = "https://gatus.test/api/v1/endpoints/visualci_webhook-redelivery/external";

fn app_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        use base64::Engine;
        use rsa::{Generate, pkcs1::EncodeRsaPrivateKey};
        let key = rsa::PrivateKey::generate();
        let pem = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("its PEM");
        base64::engine::general_purpose::STANDARD.encode(pem.as_bytes())
    })
}

fn github_app() -> app::config::GithubApp {
    app::config::GithubApp {
        app_id: Some("1".into()),
        private_key_base64: Some(app_key().into()),
        webhook_secret: Some("github-webhook-test".into()),
    }
}

fn heartbeat_app() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_URL", HEARTBEAT.to_string()),
            ("VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_TOKEN", "token".to_string()),
        ])
        .create()
}

fn deliveries(github: &client::HttpFake) -> usize {
    github.sent().iter().filter(|r| r.url().contains("/app/hook/deliveries")).count()
}

#[laravel::test]
async fn a_failed_connection_or_a_5xx_from_github_is_tried_again_and_a_4xx_is_not(
    _app: Application,
) -> laravel::Result<()> {
    use app::forge::github_app::hook_deliveries;
    let github = client::fake().with(
        "api.github.com/app/hook/deliveries*",
        client::sequence()
            .push(client::failed_connection())
            .push(502)
            .push(client::response().json(serde_json::json!([]))),
    );
    let (page, next) = hook_deliveries(&github_app(), None).await?;
    assert!(page.is_empty() && next.is_none());
    assert_eq!(deliveries(&github), 3, "a failed connection and a 502, then the page");

    // A refusal is the request's own fault: once, and the message says its status as before
    let github = client::fake().with("api.github.com/app/hook/deliveries*", 404);
    let error = hook_deliveries(&github_app(), None).await.unwrap_err();
    assert_eq!(deliveries(&github), 1);
    assert!(error.to_string().contains("GET /app/hook/deliveries: HTTP 404"), "{error}");

    // Failing every time: three tries, then the error
    let github = client::fake().with("api.github.com/app/hook/deliveries*", client::failed_connection());
    assert!(hook_deliveries(&github_app(), None).await.is_err());
    assert_eq!(deliveries(&github), 3);
    Ok(())
}

#[laravel::test(app = heartbeat_app)]
async fn the_heartbeat_alerts_once_two_runs_in_a_row_have_failed(_app: Application) -> laravel::Result<()> {
    let gatus = client::fake().with("gatus.test/*", 200);
    let pushed = |g: &client::HttpFake| -> Vec<String> {
        g.sent().iter().map(|r| if r.url().contains("success=true") { "ok".into() } else { "failed".into() }).collect()
    };
    let fail = || Err::<(), String>("the HTTP request to GitHub failed: operation timed out".into());
    push_after(Heartbeat::WebhookRedelivery, fail(), 2).await;
    assert!(pushed(&gatus).is_empty(), "one failed run is left to the next");
    push_after(Heartbeat::WebhookRedelivery, fail(), 2).await;
    assert_eq!(pushed(&gatus), ["failed"], "two in a row alert");
    let alerted = gatus.sent().last().map(|r| r.url().to_string()).unwrap_or_default();
    assert!(alerted.contains("2+runs+in+a+row") || alerted.contains("2%20runs%20in%20a%20row"), "{alerted}");
    // A run that works clears the count: the next failure is left to the run after it again
    push_after(Heartbeat::WebhookRedelivery, Ok(()), 2).await;
    push_after(Heartbeat::WebhookRedelivery, fail(), 2).await;
    assert_eq!(pushed(&gatus), ["failed", "ok"]);
    Ok(())
}

#[laravel::test]
async fn passing_failures_are_no_answer_429_and_5xx(_app: Application) -> laravel::Result<()> {
    use app::forge::retries::passing;
    let _github = client::fake().with("status.test/*", |r: &client::Request| {
        r.url().rsplit('/').next().and_then(|code| code.parse::<u16>().ok()).unwrap_or(200)
    });
    for (code, retried) in [(429, true), (500, true), (503, true), (403, false), (404, false), (422, false)] {
        let error = client::get(format!("https://status.test/{code}")).ensure_successful().await.unwrap_err();
        assert_eq!(passing(&error), retried, "{code}");
    }
    let _down = client::fake().with("down.test/*", client::failed_connection());
    assert!(passing(&client::get("https://down.test/x").await.unwrap_err()));
    Ok(())
}
