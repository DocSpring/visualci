//! Office documents (sc-12360): one goes to the renderer like a PDF, but only to a renderer that converts it. An older
//! renderer, still running while a deploy rolls out, takes nothing and asks again.

use laravel::testing::prelude::*;
use serde_json::{Value, json};

use super::renderer::{RENDERER, project_token, put};

const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// Ask for a render as a renderer that does or doesn't convert Office documents: the job, or null.
async fn claim(app: &Application, office: bool) -> Value {
    let claimed = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1", "text_layout": true, "office": office }))
        .await;
    claimed.assert_ok();
    claimed.json()["job"].clone()
}

#[laravel::test]
async fn an_office_document_goes_only_to_a_renderer_that_converts_it(app: Application) -> laravel::Result<()> {
    let auth = format!("Bearer {}", project_token().await?);
    let build = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": "a1b2c3d", "branch": "main", "parent_commits": [] }))
        .await
        .json()
        .clone();
    let id = build["id"].as_str().unwrap().to_string();
    let docx = b"PK\x03\x04 an Office document".to_vec();
    let sha = visualci_core::sha256_hex(&docx);
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "report", "kind": "document", "fingerprint": sha, "sha256": sha, "size": docx.len(),
            "content_type": DOCX
        }]}))
        .await
        .json()
        .clone();
    put(registered["snapshots"][0]["upload_url"].as_str().unwrap(), docx, DOCX).await;
    let finalized = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    assert_eq!(finalized.json()["state"], "processing", "waiting for its render");

    assert_eq!(claim(&app, false).await, Value::Null, "a renderer without LibreOffice takes nothing");
    let job = claim(&app, true).await;
    assert_eq!(job["source_sha256"], sha.as_str());
    Ok(())
}
