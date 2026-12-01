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
    let org = organizations::Model::create_with_owner(&ctx.db, &slug, "Org", user.id).await.unwrap();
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
