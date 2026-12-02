//! The CI API: project tokens, builds, nonces and snapshot registration.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::{
    app::App,
    models::{_entities::users, organizations, project_tokens, projects},
};

async fn project_token(ctx: &loco_rs::prelude::AppContext) -> String {
    use loco_rs::prelude::*;
    let user = users::ActiveModel {
        pid: Set(Uuid::new_v4()),
        email: Set(format!("{}@example.com", Uuid::new_v4())),
        password: Set(String::new()),
        api_key: Set(format!("lo-{}", Uuid::new_v4())),
        name: Set("owner".to_string()),
        ..Default::default()
    }
    .insert(&ctx.db)
    .await
    .unwrap();
    let slug = format!("org-{}", &Uuid::new_v4().to_string()[..8]);
    let org = organizations::Model::create_with_admin(&ctx.db, &slug, "Org", user.id).await.unwrap();
    let project = projects::Model::create(&ctx.db, org.id, "pdfs", "PDFs").await.unwrap();
    project_tokens::Model::generate(&ctx.db, project.id, "test").await.unwrap().1
}

fn build_params(nonce: Option<&str>) -> serde_json::Value {
    serde_json::json!({ "commit": "abc123", "branch": "main", "parent_commits": [], "nonce": nonce })
}

#[tokio::test]
#[serial]
async fn rejects_requests_without_a_valid_token() {
    request::<App, _, _>(|request, _ctx| async move {
        let response = request.post("/api/v1/builds").json(&build_params(None)).await;
        assert_eq!(response.status_code(), 401);
        let response = request
            .post("/api/v1/builds")
            .add_header("authorization", "Bearer vci_wrong")
            .json(&build_params(None))
            .await;
        assert_eq!(response.status_code(), 401);
    })
    .await;
}

/// The API refuses a body with a field it doesn't take, naming it, instead of ignoring it (sc-8771).
#[tokio::test]
#[serial]
async fn the_api_refuses_fields_it_does_not_take() {
    request::<App, _, _>(|request, ctx| async move {
        let auth = format!("Bearer {}", project_token(&ctx).await);
        let mut params = build_params(None);
        params["comitt"] = serde_json::json!("abc123");
        let r = request.post("/api/v1/builds").add_header("authorization", auth.clone()).json(&params).await;
        assert_eq!(r.status_code(), 422, "{}", r.text());
        assert!(r.text().contains("unknown field `comitt`") && r.text().contains("`commit`"), "{}", r.text());

        let build: serde_json::Value = request
            .post("/api/v1/builds")
            .add_header("authorization", auth.clone())
            .json(&build_params(None))
            .await
            .json();
        let id = build["id"].as_str().unwrap().to_string();
        let snapshot = serde_json::json!({
            "name": "a", "kind": "text", "sha256": "a".repeat(64), "fingerprint": "a".repeat(64), "size": 1,
            "content_type": "text/plain", "path": "a.txt",
        });
        for (path, body, field) in [
            (format!("/api/v1/builds/{id}/snapshots"), serde_json::json!({ "snapshots": [snapshot] }), "path"),
            (
                format!("/api/v1/builds/{id}/finalize"),
                serde_json::json!({ "allow_empty": true, "force": true }),
                "force",
            ),
            (
                format!("/api/v1/builds/{id}/compare"),
                serde_json::json!({ "snapshots": [{ "name": "a", "platfrom": "x" }] }),
                "platfrom",
            ),
            ("/api/v1/device/code".to_string(), serde_json::json!({ "name": "cli", "scope": "all" }), "scope"),
        ] {
            let r = request.post(&path).add_header("authorization", auth.clone()).json(&body).await;
            assert_eq!(r.status_code(), 422, "{path}: {}", r.text());
            assert!(r.text().contains(&format!("unknown field `{field}`")), "{path}: {}", r.text());
        }
    })
    .await;
}

/// The API reads numbers sent as strings ("2" for `shard_total`), and still refuses a string that isn't one (sc-8845).
#[tokio::test]
#[serial]
async fn the_api_reads_numbers_sent_as_strings() {
    request::<App, _, _>(|request, ctx| async move {
        let auth = format!("Bearer {}", project_token(&ctx).await);
        let mut params = build_params(None);
        params["shard_total"] = serde_json::json!("2");
        params["pr_number"] = serde_json::json!("12");
        let r = request.post("/api/v1/builds").add_header("authorization", auth.clone()).json(&params).await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        let pid: uuid::Uuid = r.json::<serde_json::Value>()["id"].as_str().unwrap().parse().unwrap();
        let saved = {
            use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
            visualci_server::models::_entities::builds::Entity::find()
                .filter(visualci_server::models::_entities::builds::Column::Pid.eq(pid))
                .one(&ctx.db)
                .await
                .unwrap()
                .unwrap()
        };
        assert_eq!((saved.pr_number, saved.shard_total), (Some(12), 2));
        params["shard_total"] = serde_json::json!("two");
        let r = request.post("/api/v1/builds").add_header("authorization", auth).json(&params).await;
        assert_eq!(r.status_code(), 422, "{}", r.text());
        assert!(r.text().contains("isn't a number"), "{}", r.text());
    })
    .await;
}

/// A finalize that says why the build has no snapshots ("inputs unchanged") lets it be empty and keeps the reason
/// for its summary (sc-8866).
#[tokio::test]
#[serial]
async fn finalize_takes_a_reason_for_having_no_snapshots() {
    request::<App, _, _>(|request, ctx| async move {
        let auth = format!("Bearer {}", project_token(&ctx).await);
        let mut params = build_params(None);
        params["subset"] = serde_json::json!(true);
        let r = request.post("/api/v1/builds").add_header("authorization", auth.clone()).json(&params).await;
        let id = r.json::<serde_json::Value>()["id"].as_str().unwrap().to_string();
        let r = request
            .post(&format!("/api/v1/builds/{id}/finalize"))
            .add_header("authorization", auth)
            .json(&serde_json::json!({ "empty_reason": "inputs unchanged" }))
            .await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        let saved = {
            use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
            let pid: uuid::Uuid = id.parse().unwrap();
            visualci_server::models::_entities::builds::Entity::find()
                .filter(visualci_server::models::_entities::builds::Column::Pid.eq(pid))
                .one(&ctx.db)
                .await
                .unwrap()
                .unwrap()
        };
        assert!(saved.allow_empty);
        assert_eq!(saved.empty_reason.as_deref(), Some("inputs unchanged"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn shards_with_the_same_nonce_share_a_build() {
    request::<App, _, _>(|request, ctx| async move {
        let token = project_token(&ctx).await;
        let auth = format!("Bearer {token}");
        let a: serde_json::Value = request
            .post("/api/v1/builds")
            .add_header("authorization", auth.clone())
            .json(&build_params(Some("workflow-1")))
            .await
            .json();
        let b: serde_json::Value = request
            .post("/api/v1/builds")
            .add_header("authorization", auth.clone())
            .json(&build_params(Some("workflow-1")))
            .await
            .json();
        let c: serde_json::Value =
            request.post("/api/v1/builds").add_header("authorization", auth).json(&build_params(None)).await.json();
        super::json_snapshots::record("api", "post-builds", &a);
        assert_eq!(a["id"], b["id"]);
        assert_eq!(a["number"], 1);
        assert_eq!(c["number"], 2);
        assert_eq!(a["state"], "receiving");
    })
    .await;
}

/// The same snapshot name twice in one build: the same file again is a retry and fine; other content is a naming bug
/// in the suite (two jobs or shards sending one name), so it's a 409 naming the snapshot, never a silent overwrite
/// (docspring/docspring's pdf build #6 ended in a database error instead, 1 Dec 2026).
#[tokio::test]
#[serial]
async fn a_snapshot_sent_twice_with_other_content_is_a_conflict() {
    request::<App, _, _>(|request, ctx| async move {
        let auth = format!("Bearer {}", project_token(&ctx).await);
        let build: serde_json::Value = request
            .post("/api/v1/builds")
            .add_header("authorization", auth.clone())
            .json(&build_params(None))
            .await
            .json();
        let id = build["id"].as_str().unwrap().to_string();
        let send = |sha: char| {
            let body = serde_json::json!({ "snapshots": [{
                "name": "invoice", "platform": "chrome", "kind": "image", "fingerprint": "b".repeat(64),
                "sha256": sha.to_string().repeat(64), "size": 10, "content_type": "image/png"
            }]});
            let (request, auth, id) = (&request, auth.clone(), id.clone());
            async move {
                request
                    .post(&format!("/api/v1/builds/{id}/snapshots"))
                    .add_header("authorization", auth)
                    .json(&body)
                    .await
            }
        };
        assert_eq!(send('a').await.status_code(), 200);
        assert_eq!(send('a').await.status_code(), 200, "the same file again (a retried job) is fine");
        let other = send('c').await;
        assert_eq!(other.status_code(), 409, "{}", other.text());
        assert!(
            other.text().contains("invoice (chrome) was already uploaded to this build with other content"),
            "{}",
            other.text()
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn registers_snapshots_and_asks_for_new_files() {
    request::<App, _, _>(|request, ctx| async move {
        let token = project_token(&ctx).await;
        let auth = format!("Bearer {token}");
        let build: serde_json::Value = request
            .post("/api/v1/builds")
            .add_header("authorization", auth.clone())
            .json(&build_params(None))
            .await
            .json();
        let id = build["id"].as_str().unwrap().to_string();
        let sha = "a".repeat(64);
        let snapshot = serde_json::json!({ "snapshots": [{
            "name": "invoice", "kind": "document", "fingerprint": "b".repeat(64), "sha256": sha,
            "size": 1234, "content_type": "application/pdf", "engine": "mutool"
        }]});
        let response = request
            .post(&format!("/api/v1/builds/{id}/snapshots"))
            .add_header("authorization", auth.clone())
            .json(&snapshot)
            .await;
        assert_eq!(response.status_code(), 200);
        let body: serde_json::Value = response.json();
        super::json_snapshots::record("api", "post-snapshots", &body);
        let upload = body["snapshots"][0]["upload_url"].as_str().expect("a new file needs an upload URL");
        assert!(upload.contains(&format!("blobs/{sha}")));

        let bad = serde_json::json!({ "snapshots": [{
            "name": "x", "kind": "movie", "fingerprint": "b".repeat(64), "sha256": sha, "size": 1, "content_type": "x"
        }]});
        let response = request
            .post(&format!("/api/v1/builds/{id}/snapshots"))
            .add_header("authorization", auth.clone())
            .json(&bad)
            .await;
        assert_eq!(response.status_code(), 400);
        super::json_snapshots::record("api", "post-snapshots-invalid-kind", &response.json());

        let bad_format = serde_json::json!({ "snapshots": [{
            "name": "x", "kind": "text", "fingerprint": "b".repeat(64), "sha256": sha, "size": 1,
            "content_type": "text/plain", "format": "yaml"
        }]});
        let response = request
            .post(&format!("/api/v1/builds/{id}/snapshots"))
            .add_header("authorization", auth.clone())
            .json(&bad_format)
            .await;
        assert_eq!(response.status_code(), 400);

        // Text snapshots get a format: the explicit one, else from the content type, else from the name.
        let text = |name: &str, content_type: &str, format: Option<&str>| {
            serde_json::json!({
                "name": name, "kind": "text", "fingerprint": "c".repeat(64), "sha256": "d".repeat(64), "size": 2,
                "content_type": content_type, "format": format
            })
        };
        let response = request
            .post(&format!("/api/v1/builds/{id}/snapshots"))
            .add_header("authorization", auth.clone())
            .json(&serde_json::json!({ "snapshots": [
                text("api/response", "application/json", None),
                text("page.html", "text/plain", None),
                text("tree", "text/plain", Some("html")),
                text("log", "text/plain", None),
            ]}))
            .await;
        assert_eq!(response.status_code(), 200, "{}", response.text());
        {
            use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
            use visualci_server::models::{_entities::snapshots, builds};
            let build = builds::Model::find_by_pid(&ctx.db, id.parse().unwrap()).await.unwrap();
            let rows =
                snapshots::Entity::find().filter(snapshots::Column::BuildId.eq(build.id)).all(&ctx.db).await.unwrap();
            let format = |n: &str| rows.iter().find(|r| r.name == n).and_then(|r| r.format.clone());
            assert_eq!(format("api/response").as_deref(), Some("json"));
            assert_eq!(format("page.html").as_deref(), Some("html"));
            assert_eq!(format("tree").as_deref(), Some("html"));
            assert_eq!(format("log").as_deref(), Some("text"));
        }

        let listed: serde_json::Value =
            request.get(&format!("/api/v1/builds/{id}/snapshots")).add_header("authorization", auth).await.json();
        super::json_snapshots::record("api", "get-snapshots", &listed);
        assert_eq!(listed["snapshots"].as_array().unwrap().len(), 5);
    })
    .await;
}

/// A build that stopped receiving (its CI job died before finalizing) is failed after an hour without uploads, with
/// an error that says what happened, and its check says so too. Recent ones are left alone.
#[tokio::test]
#[serial]
async fn after_an_hour_with_nothing_arriving_a_ci_build_fails_and_a_local_one_is_finished() {
    request::<App, _, _>(|request, ctx| async move {
        use sea_orm::{ConnectionTrait, DbBackend, Statement};
        use visualci_server::models::builds;
        let token = project_token(&ctx).await;
        let create = || {
            request
                .post("/api/v1/builds")
                .add_header("authorization", format!("Bearer {token}"))
                .json(&build_params(None))
        };
        let old: serde_json::Value = create().await.json();
        let old = builds::Model::find_by_pid(&ctx.db, uuid::Uuid::parse_str(old["id"].as_str().unwrap()).unwrap())
            .await
            .unwrap();
        // A local run that never finalized (a test binary has no hook at exit).
        let mut local_params = build_params(None);
        local_params["mode"] = serde_json::json!("local");
        let local: serde_json::Value = request
            .post("/api/v1/builds")
            .add_header("authorization", format!("Bearer {token}"))
            .json(&local_params)
            .await
            .json();
        let local = builds::Model::find_by_pid(&ctx.db, uuid::Uuid::parse_str(local["id"].as_str().unwrap()).unwrap())
            .await
            .unwrap();
        assert_eq!(local.mode, "local");
        // Two hours without anything arriving.
        ctx.db
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE builds SET created_at = now() - interval '2 hours', updated_at = now() - interval '2 hours' \
                 WHERE id = ANY($1)",
                [vec![old.id, local.id].into()],
            ))
            .await
            .unwrap();
        let status: serde_json::Value = request.get("/status").await.json();
        assert!(status["oldest_receiving_seconds"].as_i64().unwrap() >= 7000, "{status}");

        // The sweep leaves a build that's still arriving, and fails the abandoned one.
        let fresh: serde_json::Value = create().await.json();
        let fresh = builds::Model::find_by_pid(&ctx.db, uuid::Uuid::parse_str(fresh["id"].as_str().unwrap()).unwrap())
            .await
            .unwrap();
        assert_eq!(fresh.state, "receiving");
        let old = builds::Model::find_by_id(&ctx.db, old.id).await.unwrap();
        assert_eq!(
            (old.state.as_str(), old.conclusion.as_deref()),
            ("failed", Some("failed")),
            "creating a build expires the project's abandoned ones"
        );
        assert_eq!(old.error.as_deref(), Some(builds::ABANDONED));
        // The local one is finished as a subset of what arrived, not failed, and says why.
        let local = builds::Model::find_by_id(&ctx.db, local.id).await.unwrap();
        assert_ne!(local.state, "failed", "a local run that never finalized isn't a failure");
        assert_ne!(local.state, "receiving");
        assert!(local.subset && local.allow_empty && local.finalized_at.is_some());
        assert_eq!(local.error, None);
        let warnings: Vec<String> = serde_json::from_value(local.warnings.clone()).unwrap();
        assert_eq!(warnings.last().map(String::as_str), Some(builds::LOCAL_FINISHED), "{warnings:?}");
        assert_eq!(
            builds::Model::expire_abandoned(&ctx.db, None).await.unwrap(),
            builds::Expired::default(),
            "nothing else is old"
        );

        // Its check concludes with the reason, not "1 snapshots failed".
        let project = visualci_server::models::projects::Model::find_by_id(&ctx.db, old.project_id).await.unwrap();
        let (status, conclusion, title) = visualci_server::workers::forge_check::check_state(&old, &project, None);
        assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("failure")));
        assert_eq!(title, "Nothing arrived for this build for an hour");
        let s: serde_json::Value = request.get("/status").await.json();
        assert!(s["oldest_receiving_seconds"].as_i64().unwrap() < 60, "{s}");
    })
    .await;
}
