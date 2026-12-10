//! The CI API's builds: today's answers (tests/golden/api) for the same requests.

use crate::golden;

use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A project in a fresh organization (slugs like today's tests', `org-xxxxxxxx`), and a project token for it.
pub(crate) async fn project_token(slug: &str) -> laravel::Result<(String, i64)> {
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

/// A registration's rows go in by name and platform, whatever order the request lists them in, so two overlapping
/// registrations for one build take their rows' locks in the same order and can't deadlock (sc-11754).
#[laravel::test]
async fn a_registration_writes_its_rows_by_name_whatever_the_request_order(app: Application) -> laravel::Result<()> {
    let (token, project_id) = project_token("pdfs").await?;
    let auth = format!("Bearer {token}");
    let build = app.post("/api/v1/builds").header("authorization", &auth).json(build_params(None)).await.json().clone();
    let id = build["id"].as_str().unwrap().to_string();
    let snapshot = |name: &str, platform: &str, sha: char| {
        json!({ "name": name, "platform": platform, "kind": "image", "fingerprint": "b".repeat(64),
            "sha256": sha.to_string().repeat(64), "size": 10, "content_type": "image/png" })
    };
    let body = json!({ "snapshots": [
        snapshot("zeta", "chrome", 'a'), snapshot("alpha", "firefox", 'b'), snapshot("mid", "chrome", 'c'),
        snapshot("alpha", "chrome", 'd'),
    ]});
    app.post(format!("/api/v1/builds/{id}/snapshots")).header("authorization", &auth).json(body).await.assert_ok();
    let rows = db::query!(
        "SELECT s.name, s.platform FROM snapshots s JOIN builds b ON b.id = s.build_id \
         WHERE b.project_id = {project_id} ORDER BY s.id"
    )
    .select()
    .await?;
    let written: Vec<(String, String)> =
        rows.iter().map(|r| Ok((r.try_get("name")?, r.try_get("platform")?))).collect::<laravel::Result<_>>()?;
    let pair = |n: &str, p: &str| (n.to_string(), p.to_string());
    assert_eq!(
        written,
        [pair("alpha", "chrome"), pair("alpha", "firefox"), pair("mid", "chrome"), pair("zeta", "chrome")]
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

#[laravel::test]
async fn a_bad_token_or_build_is_refused_saying_why(app: Application) -> laravel::Result<()> {
    let missing = app.post("/api/v1/builds").json(build_params(None)).await;
    missing.assert_status(401);
    assert_eq!(missing.json()["description"], "missing project token");
    let project = app.post("/api/v1/builds").header("authorization", "Bearer vci_nope").json(build_params(None)).await;
    assert_eq!(project.json()["description"], "invalid project token");
    let personal = app.post("/api/v1/builds").header("authorization", "Bearer vcu_nope").json(build_params(None)).await;
    assert_eq!(personal.json()["description"], "invalid personal access token");

    let (token, _) = project_token("pdfs").await?;
    let auth = format!("Bearer {token}");
    for (body, says) in [
        (json!({ "commit": "not a sha!", "branch": "main" }), "commit must be"),
        (json!({ "commit": "abc", "branch": "main", "parent_commits": ["../x"] }), "parent_commits"),
        (json!({ "commit": "abc", "branch": "x".repeat(300) }), "branch must be"),
        (json!({ "commit": "abc", "branch": "main", "nonce": "" }), "nonce must be"),
    ] {
        let refused = app.post("/api/v1/builds").header("authorization", &auth).json(body).await;
        refused.assert_status(400);
        assert!(refused.text().contains(says), "{}", refused.text());
    }
    Ok(())
}

#[laravel::test]
async fn no_snapshot_is_written_when_any_in_the_request_is_invalid(app: Application) -> laravel::Result<()> {
    let (token, _) = project_token("pdfs").await?;
    let auth = format!("Bearer {token}");
    let build = app.post("/api/v1/builds").header("authorization", &auth).json(build_params(None)).await.json().clone();
    let id = build["id"].as_str().unwrap().to_string();
    let good = json!({ "name": "a", "kind": "image", "fingerprint": "b".repeat(64), "sha256": "a".repeat(64),
        "size": 1, "content_type": "image/png" });
    let bad = json!({ "name": "b", "kind": "image", "fingerprint": "b".repeat(64), "sha256": "A".repeat(64),
        "size": 1, "content_type": "image/png" });
    app.post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [good, bad] }))
        .await
        .assert_status(400);
    let count: Option<i64> = db::query!("SELECT COUNT(*) FROM snapshots").scalar().await?;
    assert_eq!(count, Some(0));
    Ok(())
}

/// `visualci upload --threshold 0.1` sends `"threshold": 0.1`, a bare float. With serde_json's `arbitrary_precision`
/// on (the app's dependencies turn it on) the lenient number reader refused it with 422 "data did not match any variant
/// of untagged enum NumberOrString", for every such upload from the cutover until this test (3 Dec 2026).
#[laravel::test]
async fn snapshots_take_a_float_threshold(app: Application) -> laravel::Result<()> {
    let (token, _) = project_token("pdfs").await?;
    let auth = format!("Bearer {token}");
    let build = app.post("/api/v1/builds").header("authorization", &auth).json(build_params(None)).await.json().clone();
    let id = build["id"].as_str().unwrap().to_string();
    let url = format!("/api/v1/builds/{id}/snapshots");
    for (name, threshold) in [("as-number", json!(0.1)), ("as-string", json!("0.1")), ("integer", json!(1))] {
        let response = app
            .post(&url)
            .header("authorization", &auth)
            .json(json!({ "snapshots": [{
                "name": name, "platform": "chrome", "kind": "image",
                "sha256": "d".repeat(64), "size": 10, "content_type": "image/png", "threshold": threshold
            }]}))
            .await;
        response.assert_ok();
    }
    let stored: Vec<(String, Option<f64>)> = laravel::db::query!(
        "SELECT name, threshold FROM snapshots WHERE build_id = (SELECT id FROM builds WHERE pid = {id}::uuid) \
         ORDER BY name"
    )
    .select_as()
    .await?;
    assert_eq!(
        stored,
        [("as-number".into(), Some(0.1)), ("as-string".into(), Some(0.1)), ("integer".into(), Some(1.0))],
        "each threshold as sent"
    );
    Ok(())
}

#[laravel::test]
async fn a_folder_build_without_a_branch_goes_to_the_default_branch(app: Application) -> laravel::Result<()> {
    // `visualci publish` from a folder outside git sends no branch, and says so.
    let (token, project_id) = project_token("pdfs").await?;
    db::query!("UPDATE projects SET default_branch = 'trunk' WHERE id = {project_id}").update().await?;
    let auth = format!("Bearer {token}");
    for params in [
        json!({ "commit": "abc123", "source": "folder" }),
        json!({ "commit": "abc124", "branch": "", "source": "folder" }),
    ] {
        let build = app.post("/api/v1/builds").header("authorization", &auth).json(params).await;
        build.assert_ok();
        let pid = build.json()["id"].as_str().unwrap().to_string();
        let branch: Option<String> = db::query!("SELECT branch FROM builds WHERE pid::text = {pid}").scalar().await?;
        assert_eq!(branch.as_deref(), Some("trunk"));
    }
    // A CI run that failed to find its branch doesn't land on the default branch: it's refused, as before.
    for params in [json!({ "commit": "abc125" }), json!({ "commit": "abc125", "branch": "" })] {
        let refused = app.post("/api/v1/builds").header("authorization", &auth).json(params).await;
        refused.assert_status(400);
        assert!(refused.text().contains("commit and branch are required"), "{}", refused.text());
    }
    let unknown = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": "abc126", "source": "ci" }))
        .await;
    unknown.assert_status(400);
    assert!(unknown.text().contains("source must be folder"), "{}", unknown.text());
    let commitless =
        app.post("/api/v1/builds").header("authorization", &auth).json(json!({ "source": "folder" })).await;
    commitless.assert_status(422);
    let count: Option<i64> = db::query!("SELECT COUNT(*) FROM builds WHERE project_id = {project_id}").scalar().await?;
    assert_eq!(count, Some(2));
    Ok(())
}
