//! A database restart in the middle of a build's run (`domain::outage`): the comparisons it interrupts aren't failed
//! for good, the run leaves the build processing for the queue's retry, and the next run compares every snapshot. The
//! object store failing after its own tries (R2's 500s, 7 Dec 2026) is treated the same way.
//! Postgres going away is simulated before the query reaches it (`before_executing`): the comparisons' writes fail with
//! a reset connection, as when the server stops, while the test's own transaction goes on.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use app::domain::{outage, processing};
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

/// Create a build of these screenshots on `commit`, upload them and finalize it. Returns its id.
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
    app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", auth).await.assert_ok();
    id
}

async fn count(build_id: i64, states: &str) -> laravel::Result<i64> {
    Ok(db::query!(
        "SELECT COUNT(*) FROM snapshots WHERE build_id = {build_id} AND state = ANY(string_to_array({states}, ','))"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

#[laravel::test]
async fn a_database_restart_mid_run_leaves_the_build_to_run_again(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let org = fixtures::organization("outage").await?;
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
        (0..4u8).map(|i| (format!("page-{i}.png"), [i * 40, 0, blue])).collect()
    };
    // The baseline processes inline (the sync queue).
    send(&app, &auth, "c1", "c0", &shots(0)).await;

    // The next build's run is the test's: the server goes away as it compares.
    let jobs = laravel::queue::fake();
    send(&app, &auth, "c2", "c1", &shots(100)).await;
    let build = Build::query()
        .filter(Build::number.eq(2))
        .filter(Build::project_id.eq(project_id))
        .first()
        .await?
        .expect("the build");
    // From here, each comparison's result fails to write as if the server had gone (marking one failed still works):
    // without the fix, the comparisons are failed for good.
    // The cache is in the database too: once a result has failed to write, the run's first tries to clear its mark
    // fail as well.
    let down = Arc::new(AtomicBool::new(true));
    let (struck, cache_down) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(2)));
    let (refusing, hit, cache_refusing) = (down.clone(), struck.clone(), cache_down.clone());
    laravel::db::manager().before_executing(move |query| {
        // A comparison's result sets the state; `mark_failed` sets the state and the error.
        let sql = query.sql.to_lowercase();
        let result = sql.starts_with("update \"snapshots\"") && sql.contains("\"state\"") && !sql.contains("\"error\"");
        let cache_delete = sql.starts_with("delete") && sql.contains("cache") && !sql.contains("lock");
        let refuse_result = refusing.load(Ordering::SeqCst) && result;
        let refuse_cache = refusing.load(Ordering::SeqCst)
            && hit.load(Ordering::SeqCst)
            && cache_delete
            && cache_refusing.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok();
        if refuse_result || refuse_cache {
            hit.store(true, Ordering::SeqCst);
            let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
            return Err(laravel::Error::from(laravel::db::sqlx::Error::Io(reset)));
        }
        Ok(())
    });
    let store = app::storage::BlobStore::current().await?;
    let version = app::http::api::builds::renderer_version();
    let stopped = processing::run(build.id, &store, &version).await;
    let error = stopped.expect_err("the run stops for the queue to try again");
    assert!(outage::database_unavailable(&error), "{error:#}");

    let after = Build::find_or_fail(build.id).await?;
    assert_eq!(after.state, "processing", "the build isn't failed: {:?}", after.error);
    assert_eq!(count(build.id, "failed").await?, 0, "no snapshot is failed for the outage");
    assert_eq!(count(build.id, "changed,unchanged").await?, 0);
    // Its mark is cleared once the cache answers again: the next run counts no dead worker.
    assert_eq!(cache_down.load(Ordering::SeqCst), 0, "the run's first tries to clear its mark were refused");
    let (died, mark) = processing::note_run_start(build.id).await?;
    assert_eq!(died, 0, "a run the outage stopped didn't die");
    mark.end(false).await?;
    // The build's lock is free for the retry.
    processing::exclusive(build.id, 0, || async { Ok(()) }).await?;
    drop(jobs);

    // The server is back: the queue's next try compares every snapshot.
    down.store(false, Ordering::SeqCst);
    processing::run(build.id, &store, &version).await?;
    let done = Build::find_or_fail(build.id).await?;
    assert_ne!(done.state, "processing", "the next run finishes the build");
    assert_ne!(done.state, "failed", "{:?}", done.error);
    assert_eq!(count(build.id, "changed").await?, 4);
    assert_eq!(count(build.id, "failed").await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_run_the_outage_stopped_leaves_the_next_runs_mark_alone(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("outage-marks").await?;
    let project_id = fixtures::project(&org, "web").await?.id;
    let build_id: i64 = db::query!(
        "INSERT INTO builds (pid, project_id, number, mode, branch, commit_sha, state, created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 1, 'ci', 'main', 'c1', 'processing', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .expect("the build");
    let mark =
        || async move { laravel::cache::get::<serde_json::Value>(&format!("builds.process-running:{build_id}")).await };
    // Run 1 stops for the outage; while it waits for the database, its hold lapses and run 2 takes the build, finding
    // run 1's mark and counting it as a dead worker.
    let (_, first) = processing::note_run_start(build_id).await?;
    let (died, second) = processing::note_run_start(build_id).await?;
    assert_eq!(died, 1, "run 2 counts run 1's mark");
    let seconds = mark().await?.expect("run 2's mark");
    // The database is back: run 1 clears up after itself, leaving run 2's mark (a run that dies now is counted).
    first.end_after_outage().await;
    assert_eq!(mark().await?, Some(seconds), "run 2's mark is left");
    // And run 1's death is taken back: run 2 ends, and the next run counts none.
    second.end(false).await?;
    let (died, third) = processing::note_run_start(build_id).await?;
    assert_eq!(died, 0, "run 1 didn't die");
    third.end(true).await?;
    Ok(())
}

/// The try past the last finds the mark of a run the outage stopped, which clears it a moment later once the database
/// is back: that run didn't die, and the build is left processing rather than failed as out of memory.
#[laravel::test]
async fn giving_up_leaves_a_mark_the_outage_stopped_run_still_clears(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("outage-give-up").await?;
    let project_id = fixtures::project(&org, "web").await?.id;
    let build_id: i64 = db::query!(
        "INSERT INTO builds (pid, project_id, number, mode, branch, commit_sha, state, created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 1, 'ci', 'main', 'c1', 'processing', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .expect("the build");
    let (_, stopped) = processing::note_run_start(build_id).await?;
    let clears = async {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        stopped.end_after_outage().await;
    };
    let (gave_up, ()) = tokio::join!(processing::give_up(build_id), clears);
    assert!(matches!(gave_up?, processing::GaveUp::Tries(_)), "no worker died");
    assert_eq!(Build::find_or_fail(build_id).await?.state, "processing");
    Ok(())
}

/// An object store that answers every request with HTTP 500, as R2 did during a Cloudflare incident (7 Dec 2026, a
/// comparison failed for good on "blob …: HTTP 500").
fn failing_store() -> app::storage::BlobStore {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
    let endpoint = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("the stream"));
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                line.clear();
            }
            let _ = stream.write_all(b"HTTP/1.1 500 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    let settings = app::config::Storage {
        endpoint,
        public_endpoint: None,
        bucket: "visualci".into(),
        region: "auto".into(),
        access_key_id: "visualci".into(),
        secret_access_key: "visualci-dev-secret".into(),
    };
    app::storage::BlobStore::new(&settings).expect("a store")
}

#[laravel::test]
async fn a_store_failing_mid_run_leaves_the_build_to_run_again(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let org = fixtures::organization("r2").await?;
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
        (0..4u8).map(|i| (format!("page-{i}.png"), [i * 40, 0, blue])).collect()
    };
    send(&app, &auth, "c1", "c0", &shots(0)).await;
    let jobs = laravel::queue::fake();
    send(&app, &auth, "c2", "c1", &shots(100)).await;
    let build = Build::query()
        .filter(Build::number.eq(2))
        .filter(Build::project_id.eq(project_id))
        .first()
        .await?
        .expect("the build");
    let version = app::http::api::builds::renderer_version();

    // Uploads already confirmed (a bundle's, or a run before the outage), so the run gets past checking them and reads
    // the images themselves: their sizes, and (sent without one) their pixel fingerprints.
    let build_id = build.id;
    db::query!(
        "UPDATE blobs SET uploaded_at = now(), width = NULL, height = NULL \
         WHERE sha256 IN (SELECT source_blob FROM snapshots WHERE build_id = {build_id})"
    )
    .update()
    .await?;
    let sent: Vec<(i64, String)> =
        db::query!("SELECT id, source_fingerprint FROM snapshots WHERE build_id = {build_id}").select_as().await?;
    db::query!("UPDATE snapshots SET source_fingerprint = '' WHERE build_id = {build_id}").update().await?;

    // Every read of the store fails, after its tries: the run stops for the queue, and nothing is failed. First at the
    // fingerprints, then (fingerprints sent) at the sizes read before comparing.
    for step in ["fingerprints", "sizes"] {
        let stopped = processing::run(build.id, &failing_store(), &version).await;
        let error = stopped.expect_err("the run stops for the queue to try again");
        assert!(outage::store_unavailable(&error), "{step}: {error:#}");
        let after = Build::find_or_fail(build.id).await?;
        assert_eq!(after.state, "processing", "{step}: the build isn't failed: {:?}", after.error);
        assert_eq!(count(build.id, "failed").await?, 0, "{step}: no snapshot is failed for the store's outage");
        for (id, fingerprint) in &sent {
            db::query!("UPDATE snapshots SET source_fingerprint = {fingerprint} WHERE id = {id}").update().await?;
        }
    }
    drop(jobs);

    // The store is back: the next try compares every snapshot
    let store = app::storage::BlobStore::current().await?;
    processing::run(build.id, &store, &version).await?;
    let done = Build::find_or_fail(build.id).await?;
    assert_ne!(done.state, "failed", "{:?}", done.error);
    assert_eq!(count(build.id, "changed").await?, 4);
    Ok(())
}
