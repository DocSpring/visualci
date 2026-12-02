//! The CI API's builds: today's answers (tests/golden/api) for the same requests.

mod golden;

use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A project in a fresh organization (slugs like today's tests', `org-xxxxxxxx`), and a project token for it.
async fn project_token(slug: &str) -> laravel::Result<(String, i64)> {
    let org_slug = format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..]);
    let org = fixtures::organization(&org_slug).await?;
    let project = fixtures::project(&org, slug).await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok((token, project_id))
}

fn build_params(nonce: Option<&str>) -> Value {
    json!({ "commit": "abc123", "branch": "main", "parent_commits": ["abc122"], "nonce": nonce })
}

#[laravel::test]
async fn shards_with_the_same_nonce_share_a_build(app: Application) -> laravel::Result<()> {
    let (token, _) = project_token("pdfs").await?;
    let auth = format!("Bearer {token}");
    let a = app.post("/api/v1/builds").header("authorization", &auth).json(build_params(Some("workflow-1"))).await;
    a.assert_ok();
    let a = a.json().clone();
    let b = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(build_params(Some("workflow-1")))
        .await
        .json()
        .clone();
    let c = app.post("/api/v1/builds").header("authorization", &auth).json(build_params(None)).await.json().clone();
    golden::check("api", "shards_with_the_same_nonce_share_a_build", "post-builds", &a);
    assert_eq!(a["id"], b["id"]);
    assert_eq!(a["number"], 1);
    assert_eq!(c["number"], 2);
    Ok(())
}

#[laravel::test]
async fn a_snapshot_sent_twice_with_other_content_is_a_conflict(app: Application) -> laravel::Result<()> {
    let (token, _) = project_token("pdfs").await?;
    let auth = format!("Bearer {token}");
    let build = app.post("/api/v1/builds").header("authorization", &auth).json(build_params(None)).await.json().clone();
    let id = build["id"].as_str().unwrap().to_string();
    let body = |sha: char| {
        json!({ "snapshots": [{
            "name": "invoice", "platform": "chrome", "kind": "image", "fingerprint": "b".repeat(64),
            "sha256": sha.to_string().repeat(64), "size": 10, "content_type": "image/png"
        }]})
    };
    let url = format!("/api/v1/builds/{id}/snapshots");
    app.post(&url).header("authorization", &auth).json(body('a')).await.assert_ok();
    app.post(&url).header("authorization", &auth).json(body('a')).await.assert_ok();
    let other = app.post(&url).header("authorization", &auth).json(body('c')).await;
    other.assert_status(409);
    assert!(
        other.text().contains("invoice (chrome) was already uploaded to this build with other content"),
        "{}",
        other.text()
    );
    Ok(())
}

#[laravel::test]
async fn registers_snapshots_and_asks_for_new_files(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (token, _) = project_token("pdfs").await?;
    let auth = format!("Bearer {token}");
    let build = app.post("/api/v1/builds").header("authorization", &auth).json(build_params(None)).await.json().clone();
    let id = build["id"].as_str().unwrap().to_string();
    let sha = "a".repeat(64);
    let url = format!("/api/v1/builds/{id}/snapshots");
    let response = app
        .post(&url)
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "invoice", "kind": "document", "fingerprint": "b".repeat(64), "sha256": sha,
            "size": 1234, "content_type": "application/pdf", "engine": "mutool"
        }]}))
        .await;
    response.assert_ok();
    golden::check("api", "registers_snapshots_and_asks_for_new_files", "post-snapshots", &response.json());

    let bad = app
        .post(&url)
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "x", "kind": "movie", "fingerprint": "b".repeat(64), "sha256": sha, "size": 1, "content_type": "x"
        }]}))
        .await;
    bad.assert_status(400);
    golden::check("api", "registers_snapshots_and_asks_for_new_files", "post-snapshots-invalid-kind", &bad.json());
    Ok(())
}

#[laravel::test]
async fn a_token_names_its_project(app: Application) -> laravel::Result<()> {
    app.post("/api/v1/builds").json(build_params(None)).await.assert_status(401);
    app.post("/api/v1/builds")
        .header("authorization", "Bearer vci_nope")
        .json(build_params(None))
        .await
        .assert_status(401);
    let (token, _) = project_token("pdfs").await?;
    let unknown = app
        .post("/api/v1/builds")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "commit": "a", "branch": "main", "comitt": "x" }))
        .await;
    unknown.assert_status(422);
    assert!(unknown.text().contains("unknown field `comitt`"), "{}", unknown.text());
    Ok(())
}
