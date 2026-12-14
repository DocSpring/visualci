//! A rerun of a failed CI job, named by the CLI's `x-visualci-ci-job` header (sc-12987): another attempt of the same
//! job replaces the snapshots its earlier attempt sent, and reopens the build that attempt closed. Two different jobs
//! sending one name with other content still conflict, as does a request that names no job.

use app::domain::processing::ABORTED;
use app::domain::reruns::reopened_warning;
use app::testing::fixtures;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use super::reruns::{BLUE, RED, build, finalize, project_token};

const RSPEC_1: &str = "aaaa.0001";
const RSPEC_2: &str = "aaaa.0002";
const CUCUMBER_2: &str = "bbbb.0002";

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

/// `POST /api/v1/builds` for the pipeline's suite, from `job` (none: no header). Returns the build.
async fn create(app: &Application, token: &str, nonce: &str, job: Option<&str>) -> Value {
    let mut request = app.post("/api/v1/builds").header("authorization", format!("Bearer {token}"));
    if let Some(job) = job {
        request = request.header("x-visualci-ci-job", job);
    }
    let made = request.json(json!({ "commit": "c1", "branch": "main", "name": "pdf", "nonce": nonce })).await;
    made.assert_ok();
    made.json().clone()
}

/// Send `name` with this colour to the build from `job`, uploading its file. Returns the status.
async fn send(app: &Application, token: &str, id: &str, name: &str, rgb: [u8; 3], job: Option<&str>) -> u16 {
    let bytes = png(rgb);
    let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
    let snapshot = json!({
        "name": name, "kind": "image", "fingerprint": visualci_core::image_hash::fingerprint_rgba(&image),
        "sha256": visualci_core::sha256_hex(&bytes), "size": bytes.len(), "content_type": "image/png"
    });
    let mut request =
        app.post(format!("/api/v1/builds/{id}/snapshots")).header("authorization", format!("Bearer {token}"));
    if let Some(job) = job {
        request = request.header("x-visualci-ci-job", job);
    }
    let registered = request.json(json!({ "snapshots": [snapshot] })).await;
    let status = registered.status().as_u16();
    if status == 200 {
        for answer in registered.json()["snapshots"].as_array().unwrap() {
            if let Some(url) = answer["upload_url"].as_str() {
                let put = fixtures::upload(url, "image/png", bytes.clone()).await;
                assert!(put.status().is_success(), "uploading: {}", put.status());
            }
        }
    }
    status
}

async fn sha_of(number: i64, name: &str) -> laravel::Result<Option<String>> {
    let id = build(number).await?.id;
    laravel::db::query!("SELECT source_blob FROM snapshots WHERE build_id = {id} AND name = {name}").scalar().await
}

#[laravel::test]
async fn another_attempt_of_a_job_replaces_the_snapshots_it_sent(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let made = create(&app, &token, "pipeline-1-pdf", Some(RSPEC_1)).await;
    let id = made["id"].as_str().unwrap();
    assert_eq!(send(&app, &token, id, "invoice.png", RED, Some(RSPEC_1)).await, 200);
    let red = sha_of(1, "invoice.png").await?;

    // Another job, or a request naming none, sending the name with other content: the naming bug is still refused
    assert_eq!(send(&app, &token, id, "invoice.png", BLUE, Some(CUCUMBER_2)).await, 409);
    assert_eq!(send(&app, &token, id, "invoice.png", BLUE, None).await, 409);
    // So is the same attempt sending it twice with other content
    assert_eq!(send(&app, &token, id, "invoice.png", BLUE, Some(RSPEC_1)).await, 409);
    assert_eq!(sha_of(1, "invoice.png").await?, red);

    // The rerun of the job (its next attempt) re-renders it: the new file replaces the first
    assert_eq!(send(&app, &token, id, "invoice.png", BLUE, Some(RSPEC_2)).await, 200);
    let blue = sha_of(1, "invoice.png").await?;
    assert_ne!(blue, red);
    // And the job it replaced can't take it back
    assert_eq!(send(&app, &token, id, "invoice.png", RED, Some(CUCUMBER_2)).await, 409);
    let done = finalize(&app, &token, id, false).await;
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(sha_of(1, "invoice.png").await?, blue);
    Ok(())
}

#[laravel::test]
async fn another_attempt_of_the_job_that_closed_a_build_reopens_it(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let auth = format!("Bearer {token}");
    let abort = async |id: &str, job: Option<&str>| {
        let mut request = app.post(format!("/api/v1/builds/{id}/abort")).header("authorization", &auth);
        if let Some(job) = job {
            request = request.header("x-visualci-ci-job", job);
        }
        request.json(json!({ "message": "uploading snapshots failed" })).await.assert_ok();
    };
    let aborted = async |number| -> laravel::Result<bool> {
        let b = build(number).await?;
        Ok(b.state == "failed" && b.error_code.as_deref() == Some(ABORTED))
    };

    // The job's first attempt closed #1
    let made = create(&app, &token, "pipeline-1-pdf", Some(RSPEC_1)).await;
    let id = made["id"].as_str().unwrap().to_string();
    assert_eq!(send(&app, &token, &id, "invoice.png", RED, Some(RSPEC_1)).await, 200);
    abort(&id, Some(RSPEC_1)).await;
    assert!(aborted(1).await?);

    // Another job of the run, the same attempt again, or a request naming no job: still closed
    for job in [Some(CUCUMBER_2), Some(RSPEC_1), None] {
        assert_eq!(create(&app, &token, "pipeline-1-pdf", job).await["id"], made["id"]);
        assert!(aborted(1).await?, "{job:?}");
    }

    // Its next attempt reopens it, sends its snapshots, and its finalize compares the build
    let again = create(&app, &token, "pipeline-1-pdf", Some(RSPEC_2)).await;
    assert_eq!(again["id"], made["id"]);
    let reopened = build(1).await?;
    assert_eq!((reopened.state.as_str(), reopened.error_code.as_deref()), ("receiving", None), "{reopened:?}");
    let warning = reopened_warning(Some(ABORTED));
    assert_eq!(warning, "Reopened for a rerun after its CI job closed it.");
    assert_eq!(serde_json::from_value::<Vec<String>>(reopened.warnings.clone())?, vec![warning]);
    assert_eq!(send(&app, &token, &id, "invoice.png", BLUE, Some(RSPEC_2)).await, 200);
    assert_eq!(finalize(&app, &token, &id, false).await["state"], "completed");

    // A build closed by a request that named no job is never reopened by one
    let made = create(&app, &token, "pipeline-2-pdf", Some(RSPEC_1)).await;
    abort(made["id"].as_str().unwrap(), None).await;
    create(&app, &token, "pipeline-2-pdf", Some(RSPEC_2)).await;
    assert!(aborted(2).await?);
    Ok(())
}
