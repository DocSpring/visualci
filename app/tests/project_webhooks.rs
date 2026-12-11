//! A project's outbound webhook (`domain::project_webhooks`, `jobs::project_webhooks`): set with a secret (never shown
//! again), its builds' events posted and signed, a refusal tried again later, and a removed webhook's deliveries
//! skipped.

use std::sync::{Arc, Mutex};

use app::domain::projects::{self, SettingsChange};
use app::jobs::project_webhooks::{deliver, signature};
use app::models::Project;
use laravel::db;
use laravel::testing::prelude::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::baselines::{GREEN, RED, World, review_as, reviewer, world};

const SECRET: &str = "a-secret-of-sixteen-plus";

/// One request the endpoint got: its headers (lower-cased names) and body.
#[derive(Clone, Debug)]
pub(crate) struct Got {
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Got {
    pub(crate) fn header(&self, name: &str) -> &str {
        self.headers.iter().find(|(n, _)| n == name).map_or("", |(_, v)| v.as_str())
    }
    pub(crate) fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

/// A local endpoint answering every request with `status`: its URL and what it got (`review_reminders` uses it as
/// Slack).
pub(crate) async fn endpoint(status: Arc<Mutex<u16>>) -> (String, Arc<Mutex<Vec<Got>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}/hook", listener.local_addr().unwrap().port());
    let got = Arc::new(Mutex::new(Vec::new()));
    let seen = got.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            // Headers, then as much body as Content-Length says
            let (head_end, length) = loop {
                let n = socket.read(&mut chunk).await.unwrap_or(0);
                if n == 0 {
                    break (buf.len(), 0);
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                        .unwrap_or(0);
                    break (i + 4, length);
                }
            };
            while buf.len() < head_end + length {
                let n = socket.read(&mut chunk).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&buf[..head_end.saturating_sub(4)]).to_string();
            let headers = head
                .lines()
                .skip(1)
                .filter_map(|l| l.split_once(':').map(|(n, v)| (n.trim().to_lowercase(), v.trim().to_string())))
                .collect();
            seen.lock().unwrap().push(Got { headers, body: buf[head_end..].to_vec() });
            let code = *status.lock().unwrap();
            let reply = format!("HTTP/1.1 {code} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
            let _ = socket.write_all(reply.as_bytes()).await;
        }
    });
    (url, got)
}

/// A world whose project posts to `url`, a reviewer, and a pull request's build waiting for review over main's.
async fn hooked(app: &Application, url: &str) -> laravel::Result<(World, app::models::User, app::models::Build)> {
    let w = world().await?;
    projects::change_settings(w.project.clone(), None, change(Some(url), Some(SECRET))).await?.unwrap();
    let ada = reviewer(&w).await?;
    w.build(app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let pr = w.build_into(app, "a1", "feat", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    Ok((w, ada, pr))
}

fn change(url: Option<&str>, secret: Option<&str>) -> SettingsChange {
    SettingsChange {
        webhook_url: url.map(str::to_string),
        webhook_secret: secret.map(str::to_string),
        ..SettingsChange::default()
    }
}

#[laravel::test]
async fn a_webhook_needs_a_secret_that_is_never_shown_again(_app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let p = w.project.clone();
    let url = "https://hooks.example.com/visualci";
    let refused = projects::change_settings(p.clone(), None, change(Some(url), None)).await?;
    assert!(refused.unwrap_err().contains("needs a secret"));
    let short = projects::change_settings(p.clone(), None, change(Some(url), Some("short"))).await?;
    assert!(short.unwrap_err().contains("at least 16"));
    let bad = projects::change_settings(p.clone(), None, change(Some("ftp://x"), Some(SECRET))).await?;
    assert!(bad.unwrap_err().contains("https://"));

    let p = projects::change_settings(p, None, change(Some(url), Some(SECRET))).await?.unwrap();
    let settings = serde_json::to_value(projects::Settings::of(&p).await?)?;
    assert_eq!(settings["webhook"]["url"], url);
    assert_eq!(settings["webhook"]["secret_set"], true);
    assert!(!settings.to_string().contains(SECRET), "the secret is never shown");
    // A new URL keeps the secret; an empty one removes both
    let p = projects::change_settings(p, None, change(Some("https://other.example.com/"), None)).await?.unwrap();
    assert!(p.webhook_secret_enc.is_some());
    let p = projects::change_settings(p, None, change(Some(""), None)).await?.unwrap();
    assert_eq!((&p.webhook_url, &p.webhook_secret_enc), (&None, &None));

    // A webhook that won't do refuses the whole change: nothing else in it is saved
    let both = SettingsChange {
        approvers_mode: Some("only".into()),
        approvers: Some(vec!["ada".into()]),
        ..change(Some(url), Some("short"))
    };
    assert!(projects::change_settings(p.clone(), None, both).await?.is_err());
    let settings = projects::Settings::of(&Project::find_or_fail(p.id).await?).await?;
    assert_eq!((settings.approvers_mode.as_str(), settings.approvers.len()), ("except", 0));
    Ok(())
}

#[laravel::test]
async fn a_failed_build_and_a_return_to_an_earlier_state_are_sent_too(app: Application) -> laravel::Result<()> {
    Box::pin(returns(app)).await
}

async fn returns(app: Application) -> laravel::Result<()> {
    let (w, ada, pr) = hooked(&app, "http://127.0.0.1:9/").await?;
    let pr_id = pr.id;
    let events = || async move {
        db::query!(
            "SELECT event || ':' || (payload->'build'->>'review_state') AS e FROM webhook_deliveries \
             WHERE build_id = {pr_id} ORDER BY id"
        )
        .select()
        .await
        .map(|rows| rows.iter().map(|r| r.try_get::<String>("e").unwrap()).collect::<Vec<_>>())
    };
    for verdict in ["approve", "reject", "approve"] {
        let build = app::models::Build::find_or_fail(pr_id).await?;
        review_as(build, Some(ada.id), verdict, &[]).await?;
        app::events::BuildChanged { build_id: pr_id }.dispatch().await?;
    }
    // Once more with nothing new: nothing sent
    app::events::BuildChanged { build_id: pr_id }.dispatch().await?;
    assert_eq!(
        events().await?,
        [
            "build.completed:pending",
            "build.waiting:pending",
            "build.completed:approved",
            "build.completed:rejected",
            "build.completed:approved"
        ]
    );

    // A build that fails (timed out, out of credits) is concluded too
    let failed = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let fid = failed.id;
    db::query!("DELETE FROM webhook_deliveries WHERE build_id = {fid}").update().await?;
    db::query!("UPDATE builds SET state = 'failed', conclusion = NULL WHERE id = {fid}").update().await?;
    app::events::BuildChanged { build_id: fid }.dispatch().await?;
    let sent: Option<String> = db::query!(
        "SELECT payload->'build'->>'state' FROM webhook_deliveries WHERE build_id = {fid} AND event = 'build.completed'"
    )
    .scalar()
    .await?;
    assert_eq!(sent.as_deref(), Some("failed"));
    Ok(())
}

#[laravel::test]
async fn a_builds_events_are_posted_signed_and_retried(app: Application) -> laravel::Result<()> {
    Box::pin(posted(app)).await
}

async fn posted(app: Application) -> laravel::Result<()> {
    let status = Arc::new(Mutex::new(200));
    let (url, got) = endpoint(status.clone()).await;
    let (w, ada, pr) = hooked(&app, &url).await?;
    assert_eq!(pr.review_state, "pending");
    deliver().await?;
    let events: Vec<(String, String)> = {
        let got = got.lock().unwrap();
        got.iter()
            .map(|g| (g.header("x-visualci-event").to_string(), g.json()["build"]["branch"].to_string()))
            .collect()
    };
    for wanted in [("build.completed", "\"main\""), ("build.completed", "\"feat\""), ("build.waiting", "\"feat\"")] {
        assert!(events.iter().any(|(e, b)| (e.as_str(), b.as_str()) == wanted), "{wanted:?} in {events:?}");
    }
    // Each is signed with the secret, as GitHub signs, and says which delivery it is
    let waiting =
        got.lock().unwrap().iter().find(|g| g.header("x-visualci-event") == "build.waiting").cloned().unwrap();
    assert_eq!(waiting.header("x-visualci-signature-256"), signature(SECRET, &waiting.body));
    assert!(waiting.header("x-visualci-delivery").parse::<i64>().is_ok());
    let body = waiting.json();
    assert_eq!(
        (body["build"]["number"].as_i64(), body["build"]["review_state"].as_str()),
        (Some(i64::from(pr.number)), Some("pending"))
    );
    assert!(body["build"]["url"].as_str().unwrap().ends_with(&format!("/builds/{}", pr.number)));

    // The endpoint refuses: the approval's event waits to be tried again later
    *status.lock().unwrap() = 500;
    review_as(pr.clone(), Some(ada.id), "approve", &[]).await?;
    // As the web app and MCP server dispatch it after a review
    app::events::BuildChanged { build_id: pr.id }.dispatch().await?;
    deliver().await?;
    let pid = w.project.id;
    let row = db::query!(
        "SELECT state, attempts, response_status, due_at > now() AS later FROM webhook_deliveries \
         WHERE project_id = {pid} AND event = 'build.completed' AND payload->'build'->>'review_state' = 'approved'"
    )
    .select_one()
    .await?
    .expect("the approval's event");
    assert_eq!(row.try_get::<String>("state")?, "pending");
    assert_eq!(row.try_get::<Option<i32>>("response_status")?, Some(500));
    assert!(row.try_get::<bool>("later")?, "tried again later, not at once");
    let before = got.lock().unwrap().len();
    deliver().await?;
    assert_eq!(got.lock().unwrap().len(), before, "not due yet");

    // Removed: what's left is skipped
    db::query!("UPDATE webhook_deliveries SET due_at = now() WHERE project_id = {pid} AND state = 'pending'")
        .update()
        .await?;
    let p = Project::find_or_fail(pid).await?;
    projects::change_settings(p, None, change(Some(""), None)).await?.unwrap();
    deliver().await?;
    let skipped: i64 =
        db::query!("SELECT COUNT(*) FROM webhook_deliveries WHERE project_id = {pid} AND state = 'skipped'")
            .scalar()
            .await?
            .unwrap_or(0);
    assert_eq!(skipped, 1);
    Ok(())
}
