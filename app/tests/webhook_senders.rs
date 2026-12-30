//! `/webhooks/github` and GitHub's hook addresses (`forge::webhook_senders`): a sender outside them is refused (403,
//! before its body is read) while the addresses are under a day old; with older addresses, none yet, or a proxy in
//! front that isn't trusted, it's read within the outside budget. Each refusal is counted, and `/status` says how old the addresses are
//! and which forge's look changed, for the alerts. GitLab's side is in `gitlab_webhook.rs`.

use app::forge::webhook_senders::{GITHUB_REFUSE_SECONDS, REPEATS, metrics};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

fn github() -> Application {
    let app = app::testing::configure()
        .with_envs([("VISUALCI_GITHUB_WEBHOOK_SECRET", "github-webhook-test"), ("VISUALCI_GITHUB_APP_ID", "4242")])
        .create();
    // Refusals are marked per clock hour: a test running across the hour would look in the next hour's key
    app.freeze_time();
    app
}

const GITHUB: [u8; 4] = [192, 30, 252, 10];
const STRANGER: [u8; 4] = [203, 0, 113, 9];

/// GitHub's hook addresses as the refresh stores them, read `age` seconds ago.
async fn addresses(age: i64) -> laravel::Result<()> {
    use laravel::time::ToSpan;
    laravel::cache::put("github:hook-addresses", vec!["192.30.252.0/22".to_string()], 7.days()).await?;
    laravel::cache::put("github:hook-addresses-at", laravel::now().timestamp().as_second() - age, 7.days()).await?;
    Ok(())
}

/// A delivery from `ip` for App `app`, with a well-formed signature that doesn't match: a 401 once its body is read.
async fn deliver(app: &Application, ip: [u8; 4], target: &str) -> TestResponse {
    app.post("/webhooks/github")
        .with_ip(ip)
        .header("x-github-event", "ping")
        .header("x-github-delivery", "5b4c2a10-1d2e-11f0-8a3c-0e4f5a6b7c8d")
        .header("x-github-hook-installation-target-id", target)
        .header("x-hub-signature-256", format!("sha256={}", "0".repeat(64)))
        .json(json!({ "zen": "x" }))
        .await
}

/// This process's count of `metric` for GitHub, from `/metrics`'s text.
fn count(metric: &str) -> u64 {
    let line = format!("{metric}{{forge=\"github\"}} ");
    metrics().lines().find_map(|l| l.strip_prefix(&line)?.parse().ok()).expect("the metric")
}

fn hour() -> i64 {
    laravel::now().timestamp().as_second().div_euclid(3600)
}

async fn marked(kind: &str, hour: i64) -> bool {
    laravel::cache::get::<bool>(&format!("webhooks:github:{kind}:{hour}")).await.ok().flatten() == Some(true)
}

#[laravel::test(app = github)]
async fn a_sender_outside_fresh_addresses_is_refused_and_counted(app: Application) -> laravel::Result<()> {
    addresses(60).await?;
    let before = count("visualci_webhooks_refused_total");
    // Not for this App: a scanner's, refused and counted, but no sign the addresses changed
    deliver(&app, STRANGER, "1").await.assert_status(403);
    assert!(!marked("refused", hour()).await);
    deliver(&app, STRANGER, "4242").await.assert_status(403);
    assert!(!marked("refused", hour()).await, "once could be a stranger who copied a delivery's headers");
    for _ in 1..REPEATS {
        deliver(&app, STRANGER, "4242").await.assert_status(403);
    }
    assert!(marked("refused", hour()).await, "for this App, repeated from one network: GitHub's new addresses?");
    // Other tests in this binary may refuse at the same time: at least these
    assert!(count("visualci_webhooks_refused_total") >= before + 1 + REPEATS as u64);
    // GitHub's own address is read and its signature checked
    deliver(&app, GITHUB, "4242").await.assert_status(401);
    assert!(marked("accepted", hour()).await);
    Ok(())
}

#[laravel::test(app = github)]
async fn addresses_over_a_day_old_refuse_nobody(app: Application) -> laravel::Result<()> {
    addresses(GITHUB_REFUSE_SECONDS + 60).await?;
    deliver(&app, STRANGER, "4242").await.assert_status(401);
    deliver(&app, GITHUB, "4242").await.assert_status(401);
    Ok(())
}

#[laravel::test(app = github)]
async fn no_addresses_yet_refuse_nobody(app: Application) -> laravel::Result<()> {
    deliver(&app, STRANGER, "4242").await.assert_status(401);
    // Addresses without when they were read: nobody refused either
    use laravel::time::ToSpan;
    laravel::cache::put("github:hook-addresses", vec!["192.30.252.0/22".to_string()], 7.days()).await?;
    deliver(&app, STRANGER, "4242").await.assert_status(401);
    Ok(())
}

/// A private or loopback address means a proxy in front isn't in `VISUALCI_TRUSTED_PROXIES`, and every request would
/// look alike: never refused (read within the outside budget), and counted, beside the error it logs.
#[laravel::test(app = github)]
async fn a_proxy_that_isnt_trusted_is_never_refused(app: Application) -> laravel::Result<()> {
    addresses(60).await?;
    let before = count("visualci_webhooks_untrusted_proxy_total");
    for proxy in [[10, 42, 4, 7], [127, 0, 0, 1], [192, 168, 1, 2]] {
        deliver(&app, proxy, "4242").await.assert_status(401);
    }
    assert!(count("visualci_webhooks_untrusted_proxy_total") >= before + 3);
    Ok(())
}

/// `/status` reports the addresses' age (-1 before they're read), which Gatus alerts on past two hours
/// (docs/deploy.md), well before they're too old to refuse anyone.
#[laravel::test(app = github)]
async fn status_says_how_old_the_addresses_are(app: Application) -> laravel::Result<()> {
    app.get("/status").await.assert_json_path("github_hook_addresses_seconds", -1);
    addresses(300).await?;
    let age = app.get("/status").await.json()["github_hook_addresses_seconds"].as_i64().unwrap();
    assert!((300..310).contains(&age), "{age}");
    const { assert!(2 * 3600 < GITHUB_REFUSE_SECONDS, "the alert fires before refusals stop") };
    Ok(())
}

/// A forge whose last full hour refused deliveries that looked real and accepted none has probably moved its
/// addresses: `/status` names it (`webhook_addresses_suspect`), and Gatus alerts.
#[laravel::test(app = github)]
async fn status_names_a_forge_whose_deliveries_were_all_refused(app: Application) -> laravel::Result<()> {
    use laravel::time::ToSpan;
    let mark = async |forge: &str, kind: &str, hour: i64| {
        laravel::cache::put(&format!("webhooks:{forge}:{kind}:{hour}"), true, 3.hours()).await
    };
    let suspect = async || app.get("/status").await.json()["webhook_addresses_suspect"].clone();
    assert_eq!(suspect().await, json!([]));
    // This hour's refusals wait for the hour to end: its deliveries may still come
    mark("gitlab", "refused", hour()).await?;
    assert_eq!(suspect().await, json!([]));
    mark("gitlab", "refused", hour() - 1).await?;
    mark("github", "refused", hour() - 1).await?;
    mark("github", "accepted", hour() - 1).await?;
    assert_eq!(suspect().await, json!(["gitlab"]), "GitHub's hour also had deliveries from its addresses");
    Ok(())
}
