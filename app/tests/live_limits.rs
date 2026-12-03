//! The limits on open live streams, through the endpoints. In a test binary of its own: the limits count every stream
//! in the process, and other tests' streams (whose row IDs repeat across test databases) would count against these.

use app::config::Live;
use app::http::live::STREAMS;
use app::models::{Build, Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

/// Short streams, and at most one stream per principal and two per build.
fn tight_limits() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_LIVE_STREAM_SECONDS", "1")
        .with_env("VISUALCI_LIVE_MAX_STREAMS_PER_PRINCIPAL", "1")
        .with_env("VISUALCI_LIVE_MAX_STREAMS_PER_BUILD", "2")
        .create()
}

async fn person(name: &str) -> laravel::Result<User> {
    let email = format!("{name}-{}@example.com", laravel::str::uuid7().simple());
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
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

fn cli(app: &Application, build: &Build, token: &str) -> laravel::testing::TestRequest {
    app.get(format!("/api/v1/live/builds/{}", build.pid)).header("authorization", format!("Bearer {token}"))
}

#[laravel::test(app = tight_limits)]
async fn a_stream_past_a_limit_is_refused(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "web").await?;
    let token = project_token(&project).await?;
    let b = create!(Build {
        pid: laravel::str::uuid7(),
        project_id: project.id,
        number: 1,
        commit_sha: "c1",
        branch: "main",
        base_build_id: None,
    })
    .await?;
    let principal: Option<i64> = db::query!("SELECT id FROM project_tokens ORDER BY id DESC LIMIT 1").scalar().await?;
    let principal = principal.expect("the token");
    let limits = laravel::config().section::<Live>().clone();

    // The token already has its one stream open
    let held = STREAMS.take(&limits, &format!("project-token:{principal}"), None).expect("a first slot");
    let refused = cli(&app, &b, &token).await;
    refused.assert_status(429).assert_header("retry-after", "30");
    assert_eq!(refused.json()["error"], "too_many_requests");
    drop(held);
    cli(&app, &b, &token).await.assert_ok();

    // The build already has its two
    let held = [
        STREAMS.take(&limits, "user:someone", Some(b.id)).expect("slot 1"),
        STREAMS.take(&limits, "user:someone-else", Some(b.id)).expect("slot 2"),
    ];
    cli(&app, &b, &token).await.assert_status(429);
    let ada = person("ada").await?;
    fixtures::member(&org, &ada, "read").await?;
    let page = app.get("/api/ui/live/orgs/acme/projects/web/builds/1").acting_as(&ada).await;
    page.assert_status(429).assert_header("retry-after", "30");
    drop(held);
    Ok(())
}
