//! Load: the builds of a burst like the one before today's server hung (3 Dec 2026, about 20 builds of 331 snapshots
//! each in 30 minutes). Every build is unchanged, so the storage design writes no page rows for them, and all of them
//! finish within a bound on CI's Postgres. A pool that runs out answers 503 with Retry-After, never a hang.

use std::time::{Duration, Instant};

use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const BUILDS: usize = 20;
const SNAPSHOTS: usize = 331;
/// The bound for the whole burst. Measured on docspring-dev and CI in a few seconds; the bound leaves room for a slow
/// runner while still catching a regression to per-snapshot work that grows with every build.
const WITHIN: Duration = Duration::from_secs(120);

async fn project_token() -> laravel::Result<String> {
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "web").await?;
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

fn snapshots() -> Vec<Value> {
    (0..SNAPSHOTS)
        .map(|i| {
            let text = format!("snapshot {i}\nline two\n");
            let sha = visualci_core::sha256_hex(text.as_bytes());
            json!({
                "name": format!("suite/{:03}", i), "kind": "text", "fingerprint": sha, "sha256": sha,
                "size": text.len(), "content_type": "text/plain",
            })
        })
        .collect()
}

/// One CI build of every snapshot, sent the way the CLI sends it: create, register in one request, finalize.
async fn build(app: &Application, token: &str, commit: &str, parent: &str) -> Value {
    let auth = format!("Bearer {token}");
    let created = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": commit, "branch": "main", "parent_commits": [parent] }))
        .await;
    created.assert_ok();
    let id = created.json()["id"].as_str().unwrap().to_string();
    app.post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": snapshots() }))
        .await
        .assert_ok();
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    done.assert_ok();
    done.json().clone()
}

#[laravel::test]
async fn twenty_unchanged_builds_of_331_snapshots_finish_without_page_rows(app: Application) -> laravel::Result<()> {
    Box::pin(burst(app)).await
}

async fn burst(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    for i in 0..SNAPSHOTS {
        let text = format!("snapshot {i}\nline two\n");
        app::domain::blobs::put(&store, text.into_bytes(), "text/plain").await?;
    }
    let token = project_token().await?;
    let sha = |n: usize| format!("{n:040x}");
    let first = build(&app, &token, &sha(1000), &sha(999)).await;
    assert_eq!(first["state"], "completed", "{first}");
    let pages_before: i64 = db::query!("SELECT COUNT(*) FROM snapshot_pages").scalar().await?.unwrap_or_default();

    // One after another: a refreshed test database has one connection, so requests can't overlap here. The bound
    // catches per-build work that grows (per-snapshot rows for unchanged groups); a pool that runs out is the 503 test
    // below, and the concurrent burst is a benchmark against a dev server (see the PR).
    let started = Instant::now();
    let mut done = Vec::with_capacity(BUILDS);
    for n in 1..=BUILDS {
        done.push(build(&app, &token, &sha(n), &sha(1000)).await);
    }
    let took = started.elapsed();

    for b in &done {
        assert_eq!(b["state"], "completed", "{b}");
        assert_eq!(b["conclusion"], "unchanged", "{b}");
    }
    let pages_after: i64 = db::query!("SELECT COUNT(*) FROM snapshot_pages").scalar().await?.unwrap_or_default();
    assert_eq!(pages_after, pages_before, "unchanged builds store no page rows");
    println!("{BUILDS} builds of {SNAPSHOTS} unchanged snapshots in {took:?}");
    assert!(took < WITHIN, "{BUILDS} builds took {took:?}, over {WITHIN:?}");
    Ok(())
}

#[test]
fn a_pool_that_runs_out_answers_busy() {
    let timed_out = laravel::Error::from(laravel::db::sqlx::Error::PoolTimedOut);
    assert!(app::http::busy(&timed_out));
    assert!(!app::http::busy(&laravel::Error::msg("something else")));
    let response = axum::response::IntoResponse::into_response(app::http::api::ApiError::server(&timed_out));
    assert_eq!(response.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[axum::http::header::RETRY_AFTER], "5");
}
