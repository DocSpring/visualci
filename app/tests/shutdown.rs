//! A deploy's `SIGTERM` gives a build's run the time it's configured to finish, then stops it between snapshots: the
//! run releases the build and queues it again at once, and the next run finishes the build (`domain::shutdown`). Its own binary: `SIGTERM` and the stopping
//! flag are process-wide.

use app::domain::{processing, shutdown};
use app::jobs::process_build::ProcessBuild;
use app::models::Build;
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

/// Create a build of these screenshots on `commit` and upload them, without finalizing it. Returns its id.
async fn send(app: &Application, auth: &str, commit: &str, parent: &str, shots: &[(String, [u8; 3])]) -> String {
    let build = app
        .post("/api/v1/builds")
        .header("authorization", auth)
        .json(json!({ "commit": commit, "branch": "main", "parent_commits": [parent] }))
        .await;
    build.assert_ok();
    let id = build.json()["id"].as_str().unwrap().to_string();
    let mut files = Vec::new();
    let mut snapshots = Vec::new();
    for (name, rgb) in shots {
        let bytes = png(*rgb);
        let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
        snapshots.push(json!({
            "name": name, "kind": "image", "fingerprint": visualci_core::image_hash::fingerprint_rgba(&image),
            "sha256": visualci_core::sha256_hex(&bytes), "size": bytes.len(), "content_type": "image/png"
        }));
        files.push(bytes);
    }
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", auth)
        .json(json!({ "snapshots": snapshots }))
        .await;
    registered.assert_ok();
    let client = reqwest::Client::new();
    for (answer, bytes) in registered.json()["snapshots"].as_array().unwrap().iter().zip(files) {
        if let Some(url) = answer["upload_url"].as_str() {
            let put = client.put(url).header("content-type", "image/png").body(bytes).send().await.expect("an upload");
            assert!(put.status().is_success(), "uploading: {}", put.status());
        }
    }
    id
}

async fn finalize(app: &Application, auth: &str, id: &str) {
    app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", auth).await.assert_ok();
}

async fn compared(build_id: i64) -> laravel::Result<i64> {
    Ok(db::query!("SELECT COUNT(*) FROM snapshots WHERE build_id = {build_id} AND state IN ('changed', 'unchanged')")
        .scalar()
        .await?
        .unwrap_or(0))
}

#[laravel::test]
async fn a_sigterm_stops_a_run_between_snapshots_and_queues_the_build_again(app: Application) -> laravel::Result<()> {
    // As on a worker, the first job's `watch` reads the configured time: its listener runs outside the application,
    // where reading the configuration panics (VISUALCI-PROD-SERVER-A, 6 Dec 2026: the listener read it there, in its
    // log line's fields, which tests don't evaluate with logging off).
    shutdown::forget_finish_time();
    fixtures::blob_store().await?;
    let org = fixtures::organization("sigterm").await?;
    let project = fixtures::project(&org, "web").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    let auth = format!("Bearer {token}");
    let shots = |blue: u8| -> Vec<(String, [u8; 3])> {
        (0..5u8).map(|i| (format!("page-{i}.png"), [i * 40, 0, blue])).collect()
    };

    // The baseline processes inline (the sync queue), before any SIGTERM.
    let base = send(&app, &auth, "c1", "c0", &shots(0)).await;
    finalize(&app, &auth, &base).await;

    // The first ProcessBuild run (the baseline's) started the listener, having read the time first: the listener
    // never reads the configuration itself.
    assert!(shutdown::finish_time_read(), "the job read the time before the listener started");

    // The worker receives SIGTERM: the listener a ProcessBuild run starts sets the flag.
    shutdown::watch();
    let pid = std::process::id().to_string();
    let killed = std::process::Command::new("kill").args(["-TERM", &pid]).status().expect("kill runs");
    assert!(killed.success());
    for _ in 0..500 {
        if shutdown::terminated() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(shutdown::terminated(), "SIGTERM sets the flag");
    assert!(shutdown::stopping(), "the configured time (0 here) has passed");
    shutdown::finish_runs_within(3600);
    assert!(!shutdown::stopping(), "runs go on within the time they get to finish");

    // Queued jobs are held, so the runs below are the worker's: finalize queues each, and the test runs it.
    let jobs = laravel::queue::fake();
    let store = app::storage::BlobStore::current().await?;
    let version = app::http::api::builds::renderer_version();
    let build_number = |number: i64| async move {
        Build::query()
            .filter(Build::number.eq(number))
            .filter(Build::project_id.eq(project_id))
            .first()
            .await
            .map(|b| b.expect("the build"))
    };

    // Within that time, a run finishes its build rather than throw its work away.
    let first = send(&app, &auth, "c2", "c1", &shots(100)).await;
    finalize(&app, &auth, &first).await;
    let finished = build_number(2).await?;
    processing::run(finished.id, &store, &version).await?;
    let finished = Build::find_or_fail(finished.id).await?;
    assert_ne!(finished.state, "processing", "a run within the time finishes its build");
    assert_ne!(finished.state, "failed", "{:?}", finished.error);
    assert_eq!(compared(finished.id).await?, 5);
    jobs.assert_pushed_times::<ProcessBuild>(1);

    // Once that time has passed, a run stops between snapshots.
    shutdown::finish_runs_within(0);
    assert!(shutdown::stopping(), "past the time, runs stop");
    let head = send(&app, &auth, "c3", "c2", &shots(200)).await;
    finalize(&app, &auth, &head).await;
    let build = build_number(3).await?;
    processing::run(build.id, &store, &version).await?;

    let stopped = Build::find_or_fail(build.id).await?;
    assert_eq!(stopped.state, "processing", "a stopped run neither finishes nor fails the build: {:?}", stopped.error);
    assert_eq!(compared(build.id).await?, 0, "it stopped before the first comparison");
    jobs.assert_pushed_times::<ProcessBuild>(3);
    jobs.assert_pushed_where::<ProcessBuild>(|job| job.job().build_id == build.id);
    // The build's lock is free for the next worker straight away, not after its hold lapses.
    processing::exclusive(build.id, 0, || async { Ok(()) }).await?;

    // The next worker's run finishes the build.
    shutdown::reset();
    processing::run(build.id, &store, &version).await?;
    let done = Build::find_or_fail(build.id).await?;
    assert_ne!(done.state, "processing", "the next run finishes the build");
    assert_ne!(done.state, "failed", "{:?}", done.error);
    assert_eq!(compared(build.id).await?, 5);
    Ok(())
}
