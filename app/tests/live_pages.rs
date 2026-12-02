//! The web app's live streams: who may follow a project or a build, and what a stream says. A notification never
//! arrives inside a test's rolled-back transaction, so what a stream sends is tested on its own channel.

use std::time::Duration;

use app::http::live::{build_topic, changes, project_topic};
use app::models::{Build, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::stream::StreamExt;
use laravel::testing::prelude::*;
use tokio::sync::broadcast;

/// Streams of one second, so a request that's allowed to follow ends.
fn short_streams() -> Application {
    app::testing::configure().with_env("VISUALCI_LIVE_STREAM_SECONDS", "1").create()
}

async fn person(email: &str) -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: "Ada", email: email, staff: false }).await
}

#[laravel::test(app = short_streams)]
async fn members_follow_their_projects_and_builds(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "web").await?;
    let ada = person("ada@example.com").await?;
    fixtures::member(&org, &ada, "read").await?;
    create!(Build {
        pid: laravel::str::uuid7(),
        project_id: project.id,
        number: 1,
        commit_sha: "c1",
        branch: "main",
        base_build_id: None,
    })
    .await?;

    let followed = app.get("/api/ui/orgs/acme/projects/web/live").acting_as(&ada).await;
    followed.assert_ok().assert_header("content-type", "text/event-stream");
    app.get("/api/ui/orgs/acme/projects/web/builds/1/live").acting_as(&ada).await.assert_ok();
    app.get("/api/ui/orgs/acme/projects/web/builds/2/live").acting_as(&ada).await.assert_status(404);
    Ok(())
}

#[laravel::test(app = short_streams)]
async fn nobody_else_follows_a_private_project(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    fixtures::project(&org, "web").await?;
    let eve = person("eve@example.com").await?;
    app.get("/api/ui/orgs/acme/projects/web/live").acting_as(&eve).await.assert_status(404);
    app.get("/api/ui/orgs/acme/projects/web/live").header("accept", "application/json").await.assert_status(404);
    app.get("/api/ui/orgs/acme/projects/nothing/live").acting_as(&eve).await.assert_status(404);
    Ok(())
}

#[laravel::test(app = short_streams)]
async fn anyone_follows_a_public_project(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "demo").await?;
    let id = project.id;
    db::query!("UPDATE projects SET public = true WHERE id = {id}").update().await?;
    app.get("/api/ui/orgs/acme/projects/demo/live").header("accept", "application/json").await.assert_ok();
    Ok(())
}

#[tokio::test]
async fn a_burst_of_changes_is_one_event_and_other_topics_are_not_heard() {
    let (tx, rx) = broadcast::channel(16);
    let events = changes(rx, vec![build_topic(7)], Duration::from_millis(50), Duration::from_millis(400));
    let sent = async {
        tx.send(build_topic(8)).unwrap();
        tx.send(project_topic(7)).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        for _ in 0..5 {
            tx.send(build_topic(7)).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        tx.send(app::live::EVERYTHING.to_string()).unwrap();
    };
    let (events, ()) = tokio::join!(events.collect::<Vec<_>>(), sent);
    assert_eq!(events.len(), 2, "one for the burst, one for the re-read; nothing for other topics");
}

#[tokio::test]
async fn a_stream_that_fell_behind_reads_again() {
    let (tx, rx) = broadcast::channel(2);
    for n in 0..5 {
        tx.send(format!("build:{n}")).unwrap();
    }
    let events: Vec<_> =
        changes(rx, vec![build_topic(99)], Duration::from_millis(10), Duration::from_millis(200)).collect().await;
    assert_eq!(events.len(), 1, "missed notifications might have been its own");
}
