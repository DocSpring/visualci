//! Helpers the integration tests share: a solid-colour PNG, and a CI build sent through the API as a CI job sends one.

use app::models::Build;

use app::testing::fixtures;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// An 8×6 PNG of one colour.
pub fn png(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(8, 6, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A build sent with a project token: created with `build` (its commit, branch, mode, config and the rest), these
/// PNGs registered and uploaded, then finalized. The finalize answer's JSON.
pub async fn send(app: &Application, token: &str, build: Value, files: &[(&str, Vec<u8>)]) -> Value {
    let auth = format!("Bearer {token}");
    let created = app.post("/api/v1/builds").header("authorization", &auth).json(build).await;
    created.assert_ok();
    let id = created.json()["id"].as_str().unwrap().to_string();
    let list: Vec<Value> = files
        .iter()
        .map(|(name, bytes)| {
            json!({
                "name": name, "kind": "image", "sha256": visualci_core::sha256_hex(bytes), "size": bytes.len(),
                "content_type": "image/png",
                "fingerprint": visualci_core::image_hash::fingerprint_bytes(bytes).unwrap(),
            })
        })
        .collect();
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": list }))
        .await;
    registered.assert_ok();
    for (s, (_, bytes)) in registered.json()["snapshots"].as_array().unwrap().iter().zip(files) {
        if let Some(url) = s["upload_url"].as_str() {
            assert!(fixtures::upload(url, "image/png", bytes.clone()).await.status().is_success());
        }
    }
    app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await.json().clone()
}

/// The build a finalize answer (`send`'s) names, once it completed.
pub async fn built(done: &Value) -> Build {
    assert_eq!(done["state"], "completed", "{done}");
    let pid: laravel::str::Uuid = done["id"].as_str().unwrap().parse().unwrap();
    Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
}
