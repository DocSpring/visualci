//! Public galleries: only the approved default-branch version of a screenshot a `gallery` group includes is served,
//! at one stable URL each, with a manifest that doesn't change unless the images do. Each image served costs a credit;
//! a 304, a 404 or a URL with a query costs nothing.
//!
//! These need the S3-compatible blob store (MinIO on the dev box). Where it can't be reached (CI has none), they print
//! why and pass without running.

use loco_rs::testing::prelude::*;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, Set};
use serial_test::serial;
use visualci_server::{
    app::App,
    blobstore::BlobStore,
    models::{_entities::credit_transactions, _entities::users, builds, organizations, projects, snapshots},
};

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(8, 6, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const PURPLE: [u8; 3] = [128, 0, 128];

struct World<'a> {
    db: &'a sea_orm::DatabaseConnection,
    store: BlobStore,
    org: organizations::Model,
    project: projects::Model,
}

fn gallery() -> serde_json::Value {
    serde_json::json!({ "gallery": { "groups": [{ "name": "Web", "include": ["web/**"] }] } })
}

impl World<'_> {
    async fn build(&self, commit: &str, branch: &str, parents: &[&str], files: &[(&str, [u8; 3])]) -> builds::Model {
        let params: builds::CreateParams = serde_json::from_value(serde_json::json!({
            "commit": commit, "branch": branch, "parent_commits": parents, "environment": "ci", "mode": "ci",
            "config": gallery(),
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

    async fn review(&self, build: builds::Model, action: &str) -> builds::Model {
        build.review(self.db, None, &builds::Via::default(), action, None, None).await.unwrap()
    }

    async fn gallery_credits(&self) -> usize {
        credit_transactions::Entity::find()
            .filter(credit_transactions::Column::OrganizationId.eq(self.org.id))
            .filter(credit_transactions::Column::Kind.eq("gallery"))
            .all(self.db)
            .await
            .unwrap()
            .len()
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
    Some(World { db: &ctx.db, store, org, project })
}

#[tokio::test]
#[serial]
async fn only_approved_default_branch_screenshots_in_a_group_are_served() {
    request::<App, _, _>(|request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let base = format!("/g/{}/web", w.org.slug);
        w.build("A", "main", &[], &[("web/home", RED), ("web/about", GREEN), ("private/x", BLUE)]).await;

        // The manifest: the group with its two screenshots, nothing outside the globs, cacheable and readable anywhere.
        let m = request.get(&format!("{base}.json")).await;
        assert_eq!(m.status_code(), 200, "{}", m.text());
        assert_eq!(m.header("cache-control"), "public, max-age=300, s-maxage=86400");
        assert_eq!(m.header("access-control-allow-origin"), "*");
        assert_eq!(m.header("cross-origin-resource-policy"), "cross-origin");
        let manifest: serde_json::Value = m.json();
        let urls: Vec<String> = manifest["groups"][0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["url"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(manifest["groups"][0]["name"], "Web");
        assert_eq!(urls.len(), 2, "{manifest}");
        assert!(urls.iter().all(|u| u.contains("/web/web/")), "{urls:?}");
        assert_eq!(request.get(&format!("{base}.json")).await.text(), m.text(), "the manifest is stable");

        // An image: its bytes, a credit, and an ETag that answers a revalidation for free.
        let home = request.get(&format!("{base}/web/home.png")).await;
        assert_eq!(home.status_code(), 200);
        assert_eq!(home.as_bytes().to_vec(), png(RED));
        assert_eq!(home.header("content-type"), "image/png");
        assert_eq!(w.gallery_credits().await, 1);
        let etag = home.header("etag").to_str().unwrap().to_string();
        let again = request.get(&format!("{base}/web/home.png")).add_header("if-none-match", etag).await;
        assert_eq!(again.status_code(), 304);

        // Outside the globs, unknown, or with a query: 404, and free.
        for path in ["private/x.png", "web/missing.png", "web/home.jpg"] {
            assert_eq!(request.get(&format!("{base}/{path}")).await.status_code(), 404, "{path}");
        }
        assert_eq!(request.get(&format!("{base}/web/home.png?width=10")).await.status_code(), 404);
        assert_eq!(
            request.get(&format!("{base}/private/x.png")).await.header("cache-control"),
            "no-store",
            "a 404 is never cached"
        );
        assert_eq!(request.get(&format!("/g/{}/nope.json", w.org.slug)).await.status_code(), 404);
        assert_eq!(w.gallery_credits().await, 1);

        // A pending change keeps the approved image; approving it publishes the new one.
        let b = w.build("B", "main", &["A"], &[("web/home", BLUE), ("web/about", GREEN), ("private/x", BLUE)]).await;
        assert_eq!(request.get(&format!("{base}/web/home.png")).await.as_bytes().to_vec(), png(RED));
        let b = w.review(b, "approve").await;
        assert_eq!(request.get(&format!("{base}/web/home.png")).await.as_bytes().to_vec(), png(BLUE));
        // The approval purges exactly the published URLs of its screenshots, and the manifest.
        let mut stale =
            visualci_server::workers::gallery_purge::stale_urls(w.db, "https://app.visualci.com", &b).await.unwrap();
        stale.sort();
        let app = format!("https://app.visualci.com/g/{}/web", w.org.slug);
        assert_eq!(stale, vec![format!("{app}.json"), format!("{app}/web/home.png")], "not the unchanged about.png");

        // A rejected change keeps it too, and so does a change on another branch.
        let c =
            w.build("C", "main", &["B", "A"], &[("web/home", PURPLE), ("web/about", GREEN), ("private/x", BLUE)]).await;
        w.review(c, "reject").await;
        w.build("F", "feature", &["B", "A"], &[("web/home", GREEN), ("web/about", GREEN)]).await;
        assert_eq!(request.get(&format!("{base}/web/home.png")).await.as_bytes().to_vec(), png(BLUE));

        // Turned off, nothing is served.
        let mut p = projects::Model::find_by_id(w.db, w.project.id).await.unwrap().into_active_model();
        p.gallery_enabled = Set(false);
        p.update(w.db).await.unwrap();
        assert_eq!(request.get(&format!("{base}.json")).await.status_code(), 404);
        assert_eq!(request.get(&format!("{base}/web/home.png")).await.status_code(), 404);
    })
    .await;
}

/// The gallery serves from the app's own origin, so an image goes out only as the image its bytes are, never as the
/// content type a client declared: an image declared as HTML would run script there, as anyone who opens the link.
#[tokio::test]
#[serial]
async fn an_image_is_served_as_its_bytes_never_as_a_declared_html_type() {
    request::<App, _, _>(|request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", &[], &[("web/home", RED)]).await;
        // A blob stored with a hostile content type (as a client could declare before registration checked it).
        let sha = visualci_core::sha256_hex(&png(RED));
        visualci_server::models::_entities::blobs::Entity::update_many()
            .col_expr(
                visualci_server::models::_entities::blobs::Column::ContentType,
                sea_orm::sea_query::Expr::value("text/html"),
            )
            .filter(visualci_server::models::_entities::blobs::Column::Sha256.eq(sha))
            .exec(w.db)
            .await
            .unwrap();
        let home = request.get(&format!("/g/{}/web/web/home.png", w.org.slug)).await;
        assert_eq!(home.status_code(), 200);
        assert_eq!(home.header("content-type"), "image/png");
        assert_eq!(home.header("x-content-type-options"), "nosniff");
        assert_eq!(home.header("access-control-allow-origin"), "*");
        assert_eq!(home.header("cross-origin-resource-policy"), "cross-origin");
        assert!(home.header("content-security-policy").to_str().unwrap().contains("sandbox"));

        // And a client can't declare one: an image snapshot is a PNG, JPEG or WebP.
        let params: visualci_server::models::snapshots::SnapshotParams = serde_json::from_value(serde_json::json!({
            "name": "x", "kind": "image", "sha256": "a".repeat(64), "fingerprint": "b".repeat(64), "size": 10,
            "content_type": "text/html",
        }))
        .unwrap();
        assert!(params.validate().unwrap_err().contains("image/png"), "refused at registration");
    })
    .await;
}
