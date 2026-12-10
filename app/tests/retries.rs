//! Retrying a completed build's failed snapshots (`POST /api/v1/builds/{pid}/retry`, `domain::retries`): a failure
//! that may pass (the store answering 500, 7 Dec 2026) is compared again without a new CI run.

use crate::mcp_uploads::call;
use app::models::{Build, Snapshot};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

pub(crate) async fn project_token() -> laravel::Result<String> {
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

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

/// Send and finalize a build of these screenshots on `main`, with this visualci.yml (`Value::Null` for none). Its
/// build.
async fn run(app: &Application, token: &str, commit: &str, config: Value, shots: &[(&str, [u8; 3])]) -> Build {
    run_on(app, token, ("main", "default"), commit, config, shots).await
}

/// [`run`], on a branch and suite: `(branch, suite)`.
pub(crate) async fn run_on(
    app: &Application,
    token: &str,
    (branch, suite): (&str, &str),
    commit: &str,
    config: Value,
    shots: &[(&str, [u8; 3])],
) -> Build {
    run_with(app, token, json!({ "commit": commit, "branch": branch, "name": suite, "config": config }), shots).await
}

/// [`run_on`] with the build's own fields (`parent_commits`, `pr_number` and the rest).
pub(crate) async fn run_with(app: &Application, token: &str, build: Value, shots: &[(&str, [u8; 3])]) -> Build {
    let auth = format!("Bearer {token}");
    let made = app.post("/api/v1/builds").header("authorization", &auth).json(build).await;
    made.assert_ok();
    let pid = made.json()["id"].as_str().unwrap().to_string();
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
        .post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": snapshots }))
        .await;
    registered.assert_ok();
    for (answer, bytes) in registered.json()["snapshots"].as_array().unwrap().iter().zip(files) {
        if let Some(url) = answer["upload_url"].as_str() {
            let put = app::testing::fixtures::upload(url, "image/png", bytes).await;
            assert!(put.status().is_success(), "uploading: {}", put.status());
        }
    }
    app.post(format!("/api/v1/builds/{pid}/finalize")).header("authorization", &auth).await.assert_ok();
    by_pid(&pid).await
}

async fn by_pid(pid: &str) -> Build {
    let pid: laravel::str::Uuid = pid.parse().expect("a build id");
    Build::query().filter(Build::pid.eq(pid)).first().await.expect("the database").expect("the build")
}

async fn retry(app: &Application, token: &str, build: &Build) -> TestResponse {
    app.post(format!("/api/v1/builds/{}/retry", build.pid)).header("authorization", format!("Bearer {token}")).await
}

async fn snapshot(build: &Build, name: &str) -> laravel::Result<Snapshot> {
    Ok(Snapshot::query()
        .filter(Snapshot::build_id.eq(build.id) & Snapshot::name.eq(name))
        .first()
        .await?
        .expect("the snapshot"))
}

/// Fail a snapshot the way the store's outage did, and conclude the build failed, as processing would have.
async fn fail(build: &Build, name: &str) -> laravel::Result<()> {
    let id = build.id;
    db::query!(
        "UPDATE snapshots SET state = 'failed', error = 'comparison failed: blob ab12: HTTP 500 Internal Server Error' \
         WHERE build_id = {id} AND name = {name}"
    )
    .update()
    .await?;
    db::query!("UPDATE builds SET conclusion = 'failed', review_state = 'none' WHERE id = {id}").update().await?;
    Ok(())
}

/// The failed snapshot is compared again, the build concludes as if it never failed, and a reviewed visualci.yml item
/// keeps its review across the run that recreates it.
#[laravel::test]
async fn a_retry_compares_a_failed_snapshot_again(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    run(&app, &token, "c1", Value::Null, &[("g1/x/a.png", [255, 0, 0]), ("g2/x/b.png", [0, 200, 0])]).await;
    // Loosened settings: the build has a "visualci.yml" item to review.
    let loosened =
        json!({ "ignore": [{ "snapshots": "other/**", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] }] });
    let two = run(&app, &token, "c2", loosened, &[("g1/x/a.png", [0, 0, 255]), ("g2/x/b.png", [0, 200, 0])]).await;
    assert_eq!(two.state, "completed", "{:?}", two.error);
    let config = Snapshot::query()
        .filter(Snapshot::build_id.eq(two.id) & Snapshot::platform.eq("visualci"))
        .first()
        .await?
        .expect("the build's visualci.yml item");
    let config_id = config.id;
    db::query!("UPDATE snapshots SET review = 'approved' WHERE id = {config_id}").update().await?;
    // Its unchanged group g2 is read from build #1 (its own rows deleted at conclusion).
    let two_id = two.id;
    let sourced: Option<i64> =
        db::query!("SELECT COUNT(*) FROM build_groups WHERE build_id = {two_id} AND source_build_id IS NOT NULL")
            .scalar()
            .await?;
    assert_eq!(sourced, Some(1), "g2 is read from build #1");
    fail(&two, "g1/x/a.png").await?;

    let answer = retry(&app, &token, &two).await;
    answer.assert_ok();
    // The job runs inline here: the build was processed again.
    let after = Build::find_or_fail(two.id).await?;
    assert_eq!(after.state, "completed", "{:?}", after.error);
    assert_ne!(after.conclusion.as_deref(), Some("failed"));
    let a = snapshot(&after, "g1/x/a.png").await?;
    assert_eq!((a.state.as_str(), a.error), ("changed", None));
    let removed: Option<i64> =
        db::query!("SELECT COUNT(*) FROM effective_snapshots WHERE build_id = {two_id} AND state = 'removed'")
            .scalar()
            .await?;
    assert_eq!(removed, Some(0), "the group read from build #1 isn't taken for removed");
    let b: Option<String> =
        db::query!("SELECT state FROM effective_snapshots WHERE build_id = {two_id} AND name = 'g2/x/b.png'")
            .scalar()
            .await?;
    assert_eq!(b.as_deref(), Some("unchanged"));
    let config = snapshot(&after, "visualci.yml").await?;
    assert_eq!(config.review.as_deref(), Some("approved"), "the same settings keep their review");

    // Once a minute: failed again straight away, it waits.
    fail(&after, "g1/x/a.png").await?;
    let again = retry(&app, &token, &after).await;
    again.assert_status(409);
    assert!(again.json()["description"].as_str().unwrap_or_default().contains("minute"), "{}", again.json());
    Ok(())
}

/// What a retry refuses: nothing failed, only failures the test sent itself, a newer build of the suite on the branch,
/// a build still processing; and another project's build is not found.
#[laravel::test]
async fn a_retry_refuses_what_it_cant_help(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let one = run(&app, &token, "c1", Value::Null, &[("a.png", [255, 0, 0])]).await;
    let nothing = retry(&app, &token, &one).await;
    nothing.assert_status(409);
    assert!(nothing.json()["description"].as_str().unwrap_or_default().contains("nothing to retry"));

    // A failure the CI client sent (its test crashed) has no file: running the test again fixes it, not a retry.
    let id = one.id;
    let blob = snapshot(&one, "a.png").await?.source_blob;
    db::query!("UPDATE snapshots SET state = 'failed', error = 'boom', source_blob = NULL WHERE build_id = {id}")
        .update()
        .await?;
    retry(&app, &token, &one).await.assert_status(409);
    db::query!("UPDATE snapshots SET state = 'unchanged', error = NULL, source_blob = {blob} WHERE build_id = {id}")
        .update()
        .await?;

    let two = run(&app, &token, "c2", Value::Null, &[("a.png", [0, 0, 255])]).await;
    fail(&one, "a.png").await?;
    let stale = retry(&app, &token, &one).await;
    stale.assert_status(409);
    let said = stale.json()["description"].as_str().unwrap_or_default().to_string();
    assert!(said.contains(&format!("#{}", two.number)), "{said}");

    let two_id = two.id;
    fail(&two, "a.png").await?;
    db::query!("UPDATE builds SET state = 'processing' WHERE id = {two_id}").update().await?;
    retry(&app, &token, &two).await.assert_status(409);
    db::query!("UPDATE builds SET state = 'completed' WHERE id = {two_id}").update().await?;

    let other = project_token().await?;
    retry(&app, &other, &two).await.assert_status(404);

    // Approved changes would match their own approval when compared again.
    let one_id = one.id;
    db::query!("UPDATE snapshots SET review = 'approved' WHERE build_id = {two_id}").update().await?;
    let reviewed = retry(&app, &token, &two).await;
    reviewed.assert_status(409);
    assert!(reviewed.json()["description"].as_str().unwrap_or_default().contains("approved"), "{}", reviewed.json());

    // A newer build that only follows this one (a rerun of its CI jobs) doesn't stop it: it takes the result along.
    db::query!("UPDATE builds SET covered_by_build_id = {one_id} WHERE id = {two_id}").update().await?;
    retry(&app, &token, &one).await.assert_ok();
    Ok(())
}

/// A render that failed (the store down while it was drawn) is cached by fingerprint and shared: a retry gives it fresh
/// attempts and unlinks it from the snapshot, so the build's run queues it again.
#[laravel::test]
async fn a_retry_draws_a_failed_render_again(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let one = run(&app, &token, "c1", Value::Null, &[("a.png", [255, 0, 0])]).await;
    let (project_id, id) = (one.project_id, one.id);
    let blob = snapshot(&one, "a.png").await?.source_blob.expect("its file");
    let render_id: i64 = db::query!(
        "INSERT INTO renders (project_id, source_fingerprint, renderer, source_blob, state, attempts, error) \
         VALUES ({project_id}, 'fp', 'pdfbox', {blob}, 'failed', 3, 'the store answered 500') RETURNING id"
    )
    .scalar()
    .await?
    .expect("a render");
    fail(&one, "a.png").await?;
    db::query!("UPDATE snapshots SET render_id = {render_id} WHERE build_id = {id}").update().await?;
    let jobs = laravel::queue::fake().only::<app::jobs::process_build::ProcessBuild>();

    retry(&app, &token, &one).await.assert_ok();
    jobs.assert_pushed_times::<app::jobs::process_build::ProcessBuild>(1);
    let render = app::models::Render::find_or_fail(render_id).await?;
    assert_eq!((render.attempts, render.error), (0, None), "fresh attempts");
    let a = snapshot(&one, "a.png").await?;
    assert_eq!((a.state.as_str(), a.render_id, a.error), ("pending", None, None));
    assert_eq!(Build::find_or_fail(id).await?.state, "processing");
    drop(jobs);
    Ok(())
}

/// get_build names retry_failed when a snapshot failed in VisualCI (an outage's failure may pass when compared again),
/// and not for a failure the test sent itself, which a retry can't change (sc-12161).
#[laravel::test]
async fn get_build_names_retry_failed_for_failures_in_visualci(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let clean = run(&app, &token, "c1", Value::Null, &[("a.png", [255, 0, 0]), ("b.png", [0, 200, 0])]).await;
    let (_, answer) = call(&app, &token, "get_build", json!({ "build": clean.number })).await;
    assert!(answer["retry"].is_null(), "a build with no failures: {}", answer["retry"]);

    let two = run(&app, &token, "c2", Value::Null, &[("a.png", [0, 0, 255]), ("b.png", [0, 200, 0])]).await;
    fail(&two, "a.png").await?;
    let (_, answer) = call(&app, &token, "get_build", json!({ "build": two.number })).await;
    let retry = answer["retry"].as_str().unwrap_or_default();
    assert!(retry.starts_with("1 snapshot failed in VisualCI, not in the test."), "{answer}");
    assert!(retry.contains("retry_failed compares them again without a new CI run"), "{retry}");

    // A newer build on the branch: retry_failed refuses (a retry compares with the branch's current baselines), so
    // get_build doesn't offer it
    let three = run(&app, &token, "c3", Value::Null, &[("a.png", [0, 0, 255]), ("b.png", [0, 200, 0])]).await;
    let (_, answer) = call(&app, &token, "get_build", json!({ "build": two.number })).await;
    assert!(answer["retry"].is_null(), "a newer build exists: {}", answer["retry"]);
    let (_, refused) = call(&app, &token, "retry_failed", json!({ "build": two.number })).await;
    assert!(refused.to_string().contains(&format!("build #{} is newer", three.number)), "{refused}");
    let three_id = three.id;
    db::query!("DELETE FROM snapshots WHERE build_id = {three_id}").update().await?;
    db::query!("DELETE FROM builds WHERE id = {three_id}").update().await?;
    let (_, answer) = call(&app, &token, "get_build", json!({ "build": two.number })).await;
    assert!(answer["retry"].is_string(), "the newest again: {answer}");

    // The test's own failure (it sent no file) isn't VisualCI's to retry
    let id = two.id;
    db::query!("UPDATE snapshots SET source_blob = NULL WHERE build_id = {id} AND name = 'a.png'").update().await?;
    let (_, answer) = call(&app, &token, "get_build", json!({ "build": two.number })).await;
    assert!(answer["retry"].is_null(), "a failure the test sent: {}", answer["retry"]);
    Ok(())
}
