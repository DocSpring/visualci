//! Live update streams (`app::http::live`): who may follow a project or a build, that every stream starts with the
//! current state, the limits on open streams, and what a stream says when notifications arrive. A notification never
//! arrives inside a test's rolled-back transaction, so what a stream sends after its snapshot is tested on its own
//! channel.

use crate::oauth_client;

use std::time::Duration;

use app::config::Live;
use app::http::live::{Streams, next_burst, page_stream};
use app::live::{EVERYTHING, build_topic, project_topic};
use app::models::{Build, Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::stream::StreamExt;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use oauth_client::{admin_resource, connect, mcp_resource, token_of};
use serde_json::Value;
use tokio::sync::broadcast;

/// Streams of one second, so a request that's allowed to follow ends and its body can be read.
fn short_streams() -> Application {
    app::testing::configure().with_env("VISUALCI_LIVE_STREAM_SECONDS", "1").create()
}

async fn person(name: &str, staff: bool) -> laravel::Result<User> {
    let email = format!("{name}-{}@example.com", laravel::str::uuid7().simple());
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: staff }).await
}

async fn project_token(project: &Project) -> laravel::Result<String> {
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok(token)
}

async fn build(project: &Project, number: i32) -> laravel::Result<Build> {
    create!(Build {
        pid: laravel::str::uuid7(),
        project_id: project.id,
        number: number,
        commit_sha: "c1",
        branch: "main",
        base_build_id: None,
    })
    .await
}

async fn set_state(build: &Build, state: &str, conclusion: Option<&str>) -> laravel::Result<()> {
    let id = build.id;
    db::query!("UPDATE builds SET state = {state}, conclusion = {conclusion} WHERE id = {id}").update().await?;
    Ok(())
}

async fn make_public(project: &Project) -> laravel::Result<()> {
    let id = project.id;
    db::query!("UPDATE projects SET public = true WHERE id = {id}").update().await?;
    Ok(())
}

/// The events of a stream's body, as (name, data).
fn events(response: &TestResponse) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for block in response.text().split("\n\n") {
        let mut name = String::new();
        let mut data = Vec::new();
        for line in block.lines() {
            if let Some(n) = line.strip_prefix("event:") {
                name = n.trim().to_string();
            } else if let Some(d) = line.strip_prefix("data:") {
                data.push(d.trim_start().to_string());
            }
        }
        if !name.is_empty() {
            out.push((name, data.join("\n")));
        }
    }
    out
}

/// The first event, which every stream starts with: its name and data as JSON.
#[track_caller]
fn snapshot(response: &TestResponse) -> Value {
    let events = events(response);
    let (name, data) = events.first().unwrap_or_else(|| panic!("an event: {}", response.text()));
    assert_eq!(name, "snapshot", "{events:?}");
    serde_json::from_str(data).unwrap_or_else(|e| panic!("JSON ({e}): {data}"))
}

fn cli(app: &Application, build: &Build, token: &str) -> laravel::testing::TestRequest {
    app.get(format!("/api/v1/live/builds/{}", build.pid)).header("authorization", format!("Bearer {token}"))
}

#[laravel::test(app = short_streams)]
async fn members_follow_their_projects_and_builds(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "web").await?;
    let ada = person("ada", false).await?;
    fixtures::member(&org, &ada, "read").await?;
    build(&project, 1).await?;

    let followed = app.get("/api/ui/live/orgs/acme/projects/web").acting_as(&ada).await;
    followed
        .assert_ok()
        .assert_header("content-type", "text/event-stream")
        .assert_header("cache-control", "no-cache, no-transform")
        .assert_header("x-accel-buffering", "no");
    assert_eq!(snapshot(&followed), serde_json::json!({}), "a page's snapshot says read again");
    let page = app.get("/api/ui/live/orgs/acme/projects/web/builds/1").acting_as(&ada).await;
    page.assert_ok();
    snapshot(&page);
    app.get("/api/ui/live/orgs/acme/projects/web/builds/2").acting_as(&ada).await.assert_status(404);
    Ok(())
}

#[laravel::test(app = short_streams)]
async fn nobody_else_follows_a_private_project(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    fixtures::project(&org, "web").await?;
    let eve = person("eve", false).await?;
    app.get("/api/ui/live/orgs/acme/projects/web").acting_as(&eve).await.assert_status(404);
    app.get("/api/ui/live/orgs/acme/projects/web").header("accept", "application/json").await.assert_status(404);
    app.get("/api/ui/live/orgs/acme/projects/nothing").acting_as(&eve).await.assert_status(404);
    Ok(())
}

#[laravel::test(app = short_streams)]
async fn anyone_follows_a_public_projects_pages(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "demo").await?;
    make_public(&project).await?;
    let followed = app.get("/api/ui/live/orgs/acme/projects/demo").header("accept", "application/json").await;
    followed.assert_ok();
    snapshot(&followed);
    Ok(())
}

#[laravel::test(app = short_streams)]
async fn a_stream_opened_after_the_build_finished_has_its_final_state_at_once(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "web").await?;
    let token = project_token(&project).await?;
    let b = build(&project, 1).await?;
    set_state(&b, "completed", Some("unchanged")).await?;

    let streamed = cli(&app, &b, &token).await;
    streamed.assert_ok().assert_header("content-type", "text/event-stream");
    let state = snapshot(&streamed);
    assert_eq!(state["id"], b.pid.to_string());
    assert_eq!(state["state"], "completed");
    assert_eq!(state["passed"], true, "{state}");
    // The same answer as the build's own endpoint
    let shown = app.get(format!("/api/v1/builds/{}", b.pid)).header("authorization", format!("Bearer {token}")).await;
    assert_eq!(shown.json()["passed"], state["passed"]);
    assert_eq!(shown.json()["state"], state["state"]);
    Ok(())
}

#[laravel::test(app = short_streams)]
async fn a_reconnection_starts_with_the_current_state(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "web").await?;
    let token = project_token(&project).await?;
    let b = build(&project, 1).await?;
    set_state(&b, "processing", None).await?;

    let first = cli(&app, &b, &token).await;
    assert_eq!(snapshot(&first)["state"], "processing");
    assert_eq!(snapshot(&first)["passed"], Value::Null);
    // It changed while the client was away (no notification reaches it): the next stream starts with the change
    set_state(&b, "failed", None).await?;
    let again = cli(&app, &b, &token).await;
    assert_eq!(snapshot(&again)["state"], "failed");
    assert_eq!(snapshot(&again)["passed"], false);
    Ok(())
}

#[laravel::test(app = short_streams)]
async fn a_project_token_follows_only_its_own_projects_builds(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let web = fixtures::project(&org, "web").await?;
    let docs = fixtures::project(&org, "docs").await?;
    let demo = fixtures::project(&org, "demo").await?;
    make_public(&demo).await?;
    let token = project_token(&web).await?;
    let own = build(&web, 1).await?;
    let other = build(&docs, 1).await?;
    let public = build(&demo, 1).await?;

    cli(&app, &own, &token).await.assert_ok();
    cli(&app, &other, &token).await.assert_status(404);
    cli(&app, &public, &token).await.assert_status(404);
    // The UI streams by the same principal
    app.get("/api/ui/live/orgs/acme/projects/docs/builds/1")
        .header("authorization", format!("Bearer {token}"))
        .await
        .assert_status(404);
    app.get(format!("/api/v1/live/builds/{}", own.pid)).await.assert_status(401);
    cli(&app, &own, "vci_nope").await.assert_status(401);
    Ok(())
}

#[laravel::test(app = short_streams)]
async fn people_follow_their_organizations_builds_and_public_ones(app: Application) -> laravel::Result<()> {
    let acme = fixtures::organization("acme").await?;
    let web = fixtures::project(&acme, "web").await?;
    let other = fixtures::organization("other").await?;
    let private = fixtures::project(&other, "secret").await?;
    let demo = fixtures::project(&other, "demo").await?;
    make_public(&demo).await?;
    let ada = person("ada", false).await?;
    fixtures::member(&acme, &ada, "read").await?;
    let personal = format!("vcu_{}", laravel::str::uuid7().simple());
    let (hash, uid) = (app::models::token_hash(&personal), ada.id);
    db::query!(
        "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({uid}, 'laptop', {hash}, 'vcu_ab', now(), now())"
    )
    .insert()
    .await?;

    cli(&app, &build(&web, 1).await?, &personal).await.assert_ok();
    cli(&app, &build(&demo, 1).await?, &personal).await.assert_ok();
    cli(&app, &build(&private, 1).await?, &personal).await.assert_status(404);
    Ok(())
}

#[laravel::test(app = short_streams)]
async fn an_mcp_clients_oauth_token_follows_on_its_own_resource(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "web").await?;
    let grace = person("grace", true).await?;
    fixtures::member(&org, &grace, "member").await?;
    let b = build(&project, 1).await?;
    set_state(&b, "completed", Some("unchanged")).await?;

    let mcp = token_of(connect(&app, &grace, &mcp_resource(), "mcp").await);
    assert!(mcp.starts_with("vca_"), "{mcp}");
    let streamed = cli(&app, &b, &mcp).await;
    streamed.assert_ok();
    assert_eq!(snapshot(&streamed)["passed"], true);

    // A token for another resource (the admin endpoint's) isn't one for this
    let admin = token_of(connect(&app, &grace, &admin_resource(), "admin").await);
    cli(&app, &b, &admin).await.assert_status(401);
    // Nor once it's revoked
    let oauth = laravel::container::resolve::<oauth_provider_laravel::OAuth>().await?;
    oauth.disconnect_all(&oauth_provider_laravel::subject(&grace)).await?;
    cli(&app, &b, &mcp).await.assert_status(401);
    Ok(())
}

fn limits(total: usize, per_principal: usize, per_build: usize) -> Live {
    Live {
        max_streams: total,
        max_streams_per_principal: per_principal,
        max_streams_per_build: per_build,
        stream_seconds: 1800,
    }
}

#[test]
fn each_limit_refuses_the_next_stream_and_a_closed_stream_frees_its_place() {
    let streams = Streams::default();
    let per_principal = limits(10, 2, 10);
    let a = streams.take(&per_principal, "user:1", None).unwrap();
    let _b = streams.take(&per_principal, "user:1", Some(7)).unwrap();
    assert_eq!(streams.take(&per_principal, "user:1", None).err().map(|r| r.limit), Some("principal"));
    assert!(streams.take(&per_principal, "user:2", None).is_ok(), "another principal isn't counted with them");
    drop(a);
    let _c = streams.take(&per_principal, "user:1", None).expect("the closed stream's place");

    let per_build = limits(10, 10, 1);
    let streams = Streams::default();
    let _d = streams.take(&per_build, "user:1", Some(7)).unwrap();
    assert_eq!(streams.take(&per_build, "user:2", Some(7)).err().map(|r| r.limit), Some("build"));
    assert!(streams.take(&per_build, "user:2", Some(8)).is_ok());

    let total = limits(2, 10, 10);
    let streams = Streams::default();
    let _e = streams.take(&total, "user:1", None).unwrap();
    let _f = streams.take(&total, "user:2", None).unwrap();
    assert_eq!(streams.take(&total, "user:3", None).err().map(|r| r.limit), Some("total"));
    assert_eq!(streams.open(), 2);
}

#[tokio::test]
async fn a_stream_starts_with_a_snapshot_and_a_burst_of_changes_is_one_event() {
    let (tx, rx) = broadcast::channel(16);
    let slot = Streams::default().take(&limits(10, 10, 10), "user:1", None).unwrap();
    let events = page_stream(
        rx,
        vec![build_topic(7)],
        Duration::from_millis(50),
        Duration::ZERO,
        Duration::from_millis(400),
        slot,
    );
    let sent = async {
        tx.send(build_topic(8)).unwrap();
        tx.send(project_topic(7)).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        for _ in 0..5 {
            tx.send(build_topic(7)).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        tx.send(EVERYTHING.to_string()).unwrap();
    };
    let (events, ()) = tokio::join!(events.collect::<Vec<_>>(), sent);
    let names: Vec<String> = events.iter().map(|e| format!("{e:?}")).collect();
    assert_eq!(events.len(), 3, "the snapshot, one for the burst, one for the re-read; nothing for others: {names:?}");
    assert!(names[0].contains("snapshot") && names[1].contains("changed"), "{names:?}");
}

/// A processing build changes many times a second, and each `changed` makes every open page read the whole build again
/// (sc-10076): the page's stream sends at most one every gap, and still sends the last change.
#[tokio::test(start_paused = true)]
async fn a_busy_build_sends_at_most_one_change_every_gap() {
    let (tx, rx) = broadcast::channel(1024);
    let slot = Streams::default().take(&limits(10, 10, 10), "user:1", None).unwrap();
    let (coalesce, gap) = (Duration::from_millis(300), Duration::from_secs(3));
    let events = page_stream(rx, vec![build_topic(7)], coalesce, gap, Duration::from_secs(20), slot);
    let sent = async {
        // 200 changes over 10 s, one every 50 ms: the last at 9.95 s.
        for _ in 0..200 {
            tx.send(build_topic(7)).unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let started = tokio::time::Instant::now();
    let timed = events.map(|e| (started.elapsed(), format!("{e:?}")));
    let (events, ()) = tokio::join!(timed.collect::<Vec<_>>(), sent);
    let changes: Vec<Duration> = events.iter().filter(|(_, e)| e.contains("changed")).map(|(at, _)| *at).collect();
    assert_eq!(changes.len(), 5, "at 0.3, 3.3, 6.3, 9.3 and 12.3 s, not 200: {changes:?}");
    assert_eq!(changes[0], coalesce, "the first change arrives at once");
    assert!(changes.windows(2).all(|w| w[1] - w[0] >= gap), "{changes:?}");
    assert!(*changes.last().unwrap() >= Duration::from_secs(10), "the changes after 9.3 s still arrive: {changes:?}");
}

/// The gap never leaves a page stale: a build's last change (its `complete`) a second after the previous event, then
/// silence, still arrives when the gap ends, within the gap of the change itself.
#[tokio::test(start_paused = true)]
async fn the_last_change_after_a_burst_still_arrives() {
    let (tx, rx) = broadcast::channel(1024);
    let slot = Streams::default().take(&limits(10, 10, 10), "user:1", None).unwrap();
    let (coalesce, gap) = (Duration::from_millis(300), Duration::from_secs(3));
    let events = page_stream(rx, vec![build_topic(7)], coalesce, gap, Duration::from_secs(30), slot);
    let last_change = Duration::from_millis(1300);
    let sent = async {
        // A burst for half a second (sent as one event at 0.3 s), then the build completes at 1.3 s, then nothing.
        for _ in 0..10 {
            tx.send(build_topic(7)).unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(last_change - Duration::from_millis(500)).await;
        tx.send(build_topic(7)).unwrap();
    };
    let started = tokio::time::Instant::now();
    let timed = events.map(|e| (started.elapsed(), format!("{e:?}")));
    let (events, ()) = tokio::join!(timed.collect::<Vec<_>>(), sent);
    let changes: Vec<Duration> = events.iter().filter(|(_, e)| e.contains("changed")).map(|(at, _)| *at).collect();
    assert_eq!(changes, vec![coalesce, gap + coalesce], "the burst, then the completion when the gap ends");
    assert!(changes[1] - last_change <= gap, "the completion arrives within {gap:?} of happening: {changes:?}");
}

#[tokio::test]
async fn a_stream_that_fell_behind_reads_again() {
    let (tx, mut rx) = broadcast::channel(2);
    for n in 0..5 {
        tx.send(format!("build:{n}")).unwrap();
    }
    let until = tokio::time::Instant::now() + Duration::from_millis(200);
    assert!(next_burst(&mut rx, &[build_topic(99)], Duration::from_millis(10), until).await, "missed ones count");
    assert!(!next_burst(&mut rx, &[build_topic(99)], Duration::from_millis(10), until).await, "then nothing");
}

#[tokio::test]
async fn a_closed_stream_gives_its_place_back() {
    let streams = Streams::default();
    let (_tx, rx) = broadcast::channel::<String>(4);
    let slot = streams.take(&limits(10, 10, 10), "user:1", Some(1)).unwrap();
    let events =
        page_stream(rx, vec![build_topic(1)], Duration::from_millis(10), Duration::ZERO, Duration::from_secs(60), slot);
    let mut events = Box::pin(events);
    assert!(events.next().await.is_some(), "the snapshot");
    assert_eq!(streams.open(), 1);
    // The client went away: the server drops the response body, and the stream with it
    drop(events);
    assert_eq!(streams.open(), 0);
}
