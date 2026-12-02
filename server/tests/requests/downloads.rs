//! Bulk downloads (sc-8869): a build's images as one tar.zst, filtered by state, sides and glob, reused within the
//! hour, and deleted by retention after a day.
//!
//! These need the S3-compatible blob store (MinIO on the dev box). Where it can't be reached (CI has none), they print
//! why and pass without running.

use loco_rs::testing::prelude::*;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serial_test::serial;
use visualci_server::{
    app::App,
    blobstore::BlobStore,
    models::{_entities::users, builds, downloads, organizations, project_tokens, projects, snapshots},
};

fn png(rgb: [u8; 3]) -> Vec<u8> {
    // Big enough that the changed square, with the crop's margin, is smaller than the image
    let mut img = image::RgbImage::from_pixel(200, 150, image::Rgb([255, 255, 255]));
    for x in 90..110 {
        for y in 60..80 {
            img.put_pixel(x, y, image::Rgb(rgb));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

struct World<'a> {
    db: &'a sea_orm::DatabaseConnection,
    store: BlobStore,
    project: projects::Model,
    token: String,
}

impl World<'_> {
    async fn build(&self, commit: &str, parents: &[&str], files: &[(&str, [u8; 3])]) -> builds::Model {
        let params: builds::CreateParams = serde_json::from_value(serde_json::json!({
            "commit": commit, "branch": "main", "parent_commits": parents, "environment": "ci", "mode": "ci",
        }))
        .unwrap();
        let build = builds::Model::create(self.db, &self.project, &params).await.unwrap();
        let mut list = Vec::new();
        for (name, rgb) in files {
            let bytes = png(*rgb);
            let sha = self.store.put(bytes.clone(), "image/png").await.unwrap();
            let blob = visualci_server::models::blobs::Model::register(self.db, &sha, bytes.len() as i64, "image/png")
                .await
                .unwrap();
            let mut active = blob.into_active_model();
            active.uploaded_at = Set(Some(chrono::Utc::now().into()));
            active.update(self.db).await.unwrap();
            list.push(
                serde_json::from_value::<snapshots::SnapshotParams>(serde_json::json!({
                    "name": name, "kind": "image", "sha256": sha, "size": bytes.len(), "content_type": "image/png",
                    "fingerprint": visualci_core::image_hash::fingerprint_bytes(&bytes).unwrap(),
                }))
                .unwrap(),
            );
        }
        build.register_snapshots(self.db, &self.project, "test", &list).await.unwrap();
        let build = build.finalize_shard(self.db, None, false).await.unwrap();
        let id = build.id;
        assert!(build.process(self.db, &self.store, "test").await.unwrap(), "processed");
        builds::Model::find_by_id(self.db, id).await.unwrap()
    }
}

async fn world(ctx: &loco_rs::prelude::AppContext) -> Option<World<'_>> {
    use loco_rs::prelude::*;
    let store = BlobStore::from_context(ctx).ok()?;
    if let Err(e) = store.ensure_bucket().await {
        eprintln!("skipping: no blob store ({e})");
        return None;
    }
    let user = users::ActiveModel {
        pid: Set(Uuid::new_v4()),
        email: Set(format!("{}@example.com", Uuid::new_v4())),
        password: Set(String::new()),
        api_key: Set(format!("lo-{}", Uuid::new_v4())),
        name: Set("admin".to_string()),
        ..Default::default()
    }
    .insert(&ctx.db)
    .await
    .unwrap();
    let slug = format!("org-{}", &Uuid::new_v4().to_string()[..8]);
    let org = organizations::Model::create_with_admin(&ctx.db, &slug, "Org", user.id).await.unwrap();
    let project = projects::Model::create(&ctx.db, org.id, "web", "Web").await.unwrap();
    let token = project_tokens::Model::generate(&ctx.db, project.id, "test").await.unwrap().1;
    Some(World { db: &ctx.db, store, project, token })
}

#[tokio::test]
#[serial]
async fn a_builds_changed_images_download_as_one_archive() {
    request::<App, _, _>(|request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", &[], &[("web/a", RED), ("web/b", BLUE), ("other/c", RED)]).await;
        let b = w.build("B", &["A"], &[("web/a", GREEN), ("web/b", BLUE), ("other/c", BLUE)]).await;
        let auth = format!("Bearer {}", w.token);

        // The changed snapshots under web/, by build number: the worker runs inline in tests
        let r = request
            .post(&format!("/api/v1/builds/{}/downloads", b.number))
            .add_header("authorization", auth.clone())
            .json(&serde_json::json!({ "glob": "web/**", "sides": ["head", "regions"] }))
            .await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        let first: serde_json::Value = r.json();
        assert_eq!(first["state"], "ready", "{first}");
        assert_eq!(first["summary"]["snapshots"], 1, "only web/a changed under web/: {first}");
        assert_eq!(first["files"], 3, "head, regions and the manifest: {first}");

        let bytes = reqwest::get(first["url"].as_str().unwrap()).await.unwrap().bytes().await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let written = visualci_core::bundle::unpack(bytes.as_ref(), dir.path()).unwrap();
        assert_eq!(written.len(), 3, "{written:?}");
        assert_eq!(std::fs::read(dir.path().join("web/a/head.png")).unwrap(), png(GREEN));
        let regions = image::open(dir.path().join("web/a/regions.png")).unwrap();
        assert!(regions.width() < 200 && regions.height() < 150, "cropped to the change");
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["snapshots"][0]["name"], "web/a");
        assert_eq!(manifest["snapshots"][0]["pages"][0]["files"].as_array().unwrap().len(), 2);

        // The same filter within the hour: the same download, not built again
        let again: serde_json::Value = request
            .post(&format!("/api/v1/builds/{}/downloads", b.number))
            .add_header("authorization", auth.clone())
            .json(&serde_json::json!({ "glob": "web/**", "sides": ["regions", "head"] }))
            .await
            .json();
        assert_eq!(again["id"], first["id"]);
        let shown: serde_json::Value = request
            .get(&format!("/api/v1/downloads/{}", first["id"].as_str().unwrap()))
            .add_header("authorization", auth.clone())
            .await
            .json();
        assert_eq!(shown["state"], "ready");

        // A filter it doesn't know is refused, saying why
        let r = request
            .post(&format!("/api/v1/builds/{}/downloads", b.number))
            .add_header("authorization", auth)
            .json(&serde_json::json!({ "state": "new" }))
            .await;
        assert_eq!(r.status_code(), 400, "{}", r.text());
        assert!(r.text().contains("state must be one of"), "{}", r.text());

        // After a day, retention deletes the download and its archive
        let d = downloads::Model::find_by_pid(w.db, first["id"].as_str().unwrap().parse().unwrap()).await.unwrap();
        let key = d.object_key.clone().unwrap();
        let mut active = d.into_active_model();
        active.created_at = Set((chrono::Utc::now() - chrono::Duration::hours(25)).into());
        active.update(w.db).await.unwrap();
        assert_eq!(downloads::Model::prune(w.db, Some(&w.store)).await.unwrap(), 1);
        let gone = reqwest::get(w.store.object_url(&key)).await.unwrap();
        assert_eq!(gone.status().as_u16(), 404);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn another_projects_token_can_not_download_a_build() {
    request::<App, _, _>(|request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let b = w.build("A", &[], &[("web/a", RED)]).await;
        let other = world(&ctx).await.unwrap();
        let r = request
            .post(&format!("/api/v1/builds/{}/downloads", b.pid))
            .add_header("authorization", format!("Bearer {}", other.token))
            .json(&serde_json::json!({}))
            .await;
        assert_eq!(r.status_code(), 404, "{}", r.text());
    })
    .await;
}
