//! "This PR vs base": a pull request's changes against its fork point, across all of its builds, so a change approved
//! in an earlier build still shows in the end.
//!
//! These need the S3-compatible blob store (MinIO on the dev box). Where it can't be reached (CI has none), they print
//! why and pass without running.

use loco_rs::testing::prelude::*;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serial_test::serial;
use visualci_server::{
    app::App,
    blobstore::BlobStore,
    models::{_entities::users, builds, changeset, organizations, projects, snapshots},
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
    project: projects::Model,
}

impl World<'_> {
    async fn build(
        &self,
        commit: &str,
        branch: &str,
        pr: Option<i32>,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
    ) -> builds::Model {
        let params: builds::CreateParams = serde_json::from_value(serde_json::json!({
            "commit": commit, "branch": branch, "pr_number": pr, "parent_commits": parents, "environment": "ci", "mode": "ci",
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
    Some(World { db: &ctx.db, store, project })
}

fn summary(suites: &[changeset::Suite]) -> Vec<(String, &'static str, &'static str)> {
    suites[0].entries.iter().map(|e| (e.name.clone(), e.change, e.review)).collect()
}

#[tokio::test]
#[serial]
async fn a_change_approved_in_an_earlier_build_still_counts() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let main = w.build("A", "main", None, &[], &[("x", RED), ("y", GREEN), ("z", BLUE)]).await;
        // The PR's first build: x changed, z removed, w added; all approved.
        let b1 = w.build("B1", "feat", Some(7), &["A"], &[("x", BLUE), ("y", GREEN), ("w", PURPLE)]).await;
        let b1 = b1.review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        // The second build compares with those approvals: nothing changed there.
        let b2 = w.build("B2", "feat", Some(7), &["B1", "A"], &[("x", BLUE), ("y", GREEN), ("w", PURPLE)]).await;
        assert_eq!(b2.stats().changes(), 0, "the per-build view shows nothing");
        let suites = changeset::changeset(w.db, &w.project, &changeset::Target::Pr(7)).await.unwrap();
        assert_eq!(
            summary(&suites),
            vec![
                ("w".to_string(), "added", "approved"),
                ("x".to_string(), "changed", "approved"),
                ("z".to_string(), "removed", "approved"),
            ]
        );
        assert_eq!(
            (suites[0].base_build, suites[0].first_build, suites[0].head_build, suites[0].builds),
            (Some(main.number), b1.number, b2.number, 2)
        );

        // A new change waits for review; the branch gives the same answer as the PR number.
        w.build("B3", "feat", Some(7), &["B2", "B1", "A"], &[("x", BLUE), ("y", RED), ("w", PURPLE)]).await;
        let suites = changeset::changeset(w.db, &w.project, &changeset::Target::Branch("feat".into())).await.unwrap();
        assert!(summary(&suites).contains(&("y".to_string(), "changed", "pending")), "{:?}", summary(&suites));
        assert_eq!(changeset::json(&suites)["suites"][0]["pending"], 1);
        assert!(changeset::changeset(w.db, &w.project, &changeset::Target::Pr(99)).await.unwrap().is_empty());
    })
    .await;
}
