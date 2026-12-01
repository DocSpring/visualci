//! Comment threads: an open thread blocks approving its snapshot until it's resolved (rejecting still works), and
//! threads follow the branch to its newer builds.
//!
//! These need the S3-compatible blob store (MinIO on the dev box). Where it can't be reached (CI has none), they print
//! why and pass without running.

use loco_rs::testing::prelude::*;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serial_test::serial;
use visualci_server::{
    app::App,
    blobstore::BlobStore,
    models::{_entities::users, builds, comments, organizations, projects, snapshots},
};

fn png(rgb: [u8; 3]) -> Vec<u8> {
    png_sized(rgb, 8, 6)
}

fn png_sized(rgb: [u8; 3], width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(width, height, image::Rgb(rgb));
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
        files: &[(&str, Vec<u8>)],
    ) -> builds::Model {
        let params: builds::CreateParams = serde_json::from_value(serde_json::json!({
            "commit": commit, "branch": branch, "pr_number": pr, "parent_commits": parents, "environment": "ci", "mode": "ci",
        }))
        .unwrap();
        let build = builds::Model::create(self.db, &self.project, &params).await.unwrap();
        let mut list = Vec::new();
        for (name, bytes) in files {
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
                    "fingerprint": visualci_core::image_hash::fingerprint_bytes(bytes).unwrap(),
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

async fn ids(db: &sea_orm::DatabaseConnection, b: &builds::Model, name: &str) -> Option<Vec<i64>> {
    Some(
        snapshots::Model::for_build(db, b.id)
            .await
            .unwrap()
            .into_iter()
            .filter(|s| s.name == name)
            .map(|s| s.id)
            .collect(),
    )
}

fn person(id: i64) -> comments::Author {
    comments::Author { user_id: Some(id), agent: None }
}

#[tokio::test]
#[serial]
async fn an_open_thread_blocks_approval_and_follows_the_branch() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", None, &[], &[("x", png(RED)), ("y", png(GREEN))]).await;
        let b1 = w.build("B1", "feat", Some(3), &["A"], &[("x", png(BLUE)), ("y", png(PURPLE))]).await;
        let x = snapshots::Model::for_build(w.db, b1.id).await.unwrap().into_iter().find(|s| s.name == "x").unwrap();
        let place =
            comments::Place { page: Some(0), side: "head".into(), anchor: comments::Anchor::Point { x: 4.0, y: 3.0 } };
        // Pixels of the 8×6 head image: a box past its right edge is refused, naming the size.
        let bad = comments::Place { anchor: comments::Anchor::Box { x: 6.0, y: 0.0, w: 4.0, h: 2.0 }, ..place.clone() };
        let e = comments::start(w.db, &b1, &x, &bad, &person(1), "too wide").await.unwrap_err();
        assert!(e.to_string().contains("8×6 pixels"), "a box stays inside the image: {e}");
        let t = comments::start(w.db, &b1, &x, &place, &person(1), "Why is the header blue now?").await.unwrap();

        // Approving x is refused, naming the thread; approving only y works; rejecting x works.
        let e = b1.clone().review(w.db, None, &builds::Via::default(), "approve", None).await.unwrap_err();
        assert!(e.to_string().contains("open comment thread"), "approving everything includes x: {e}");
        b1.clone().review(w.db, None, &builds::Via::default(), "approve", ids(w.db, &b1, "y").await).await.unwrap();
        b1.clone().review(w.db, None, &builds::Via::default(), "reject", ids(w.db, &b1, "x").await).await.unwrap();

        // The next build of the branch still has the thread on x.
        let b2 = w.build("B2", "feat", Some(3), &["B1", "A"], &[("x", png(BLUE)), ("y", png(PURPLE))]).await;
        let open = comments::open_on(w.db, w.project.id, "feat", &[("x".into(), String::new())]).await.unwrap();
        assert_eq!(open.iter().map(|o| o.pid).collect::<Vec<_>>(), vec![t.pid]);
        assert!(
            comments::open_on(w.db, w.project.id, "main", &[("x".into(), String::new())]).await.unwrap().is_empty()
        );

        // Answered and resolved, x can be approved; a reply reopens it.
        let c = comments::reply(
            w.db,
            t.clone(),
            &comments::Author { user_id: Some(1), agent: Some("Claude Code".into()) },
            "The brand colour changed in #12.",
        )
        .await
        .unwrap();
        assert_eq!(c.author_kind, "agent");
        let t = comments::resolve(w.db, comments::thread(w.db, w.project.id, t.pid).await.unwrap(), true, Some(1))
            .await
            .unwrap();
        b2.clone().review(w.db, None, &builds::Via::default(), "approve", ids(w.db, &b2, "x").await).await.unwrap();
        comments::reply(w.db, t.clone(), &person(1), "One more thing").await.unwrap();
        assert_eq!(
            comments::open_on(w.db, w.project.id, "feat", &[("x".into(), String::new())]).await.unwrap().len(),
            1
        );

        let listed = comments::list(w.db, w.project.id, "feat", Some(("x", "")), true).await.unwrap();
        assert_eq!(listed[0]["comments"].as_array().unwrap().len(), 3);
        assert_eq!(listed[0]["anchor"], serde_json::json!({ "kind": "point", "x": 4.0, "y": 3.0 }));
        assert_eq!(listed[0]["started_in_build"], b1.number);
        assert_eq!(comments::open_by_branch(w.db, w.project.id).await.unwrap(), vec![("feat".to_string(), 1)]);
    })
    .await;
}

/// A full-page screenshot that grows at the bottom keeps its pins on the same content: anchors are pixels of the image,
/// so a thread started on a short build has the same coordinates on a taller later one, and a pin can go where only the
/// taller image reaches.
#[tokio::test]
#[serial]
async fn pins_stay_on_their_pixels_when_a_screenshot_grows() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", None, &[], &[("page", png_sized(RED, 8, 6))]).await;
        let short = w.build("B1", "feat", None, &["A"], &[("page", png_sized(BLUE, 8, 6))]).await;
        let snap = |b: &builds::Model| {
            let id = b.id;
            async move {
                snapshots::Model::for_build(w.db, id).await.unwrap().into_iter().find(|s| s.name == "page").unwrap()
            }
        };
        let header = comments::Place {
            page: Some(0),
            side: "head".into(),
            anchor: comments::Anchor::Box { x: 1.0, y: 1.0, w: 6.0, h: 2.0 },
        };
        let t = comments::start(w.db, &short, &snap(&short).await, &header, &person(1), "Header").await.unwrap();
        let footer = comments::Place { anchor: comments::Anchor::Point { x: 4.0, y: 10.0 }, ..header.clone() };
        assert!(
            comments::start(w.db, &short, &snap(&short).await, &footer, &person(1), "Footer").await.is_err(),
            "y = 10 is below the 6-pixel-tall image"
        );

        // The page grows to 12 pixels tall: the header thread keeps its pixels, and the footer now fits.
        let tall = w.build("B2", "feat", None, &["B1", "A"], &[("page", png_sized(GREEN, 8, 12))]).await;
        comments::start(w.db, &tall, &snap(&tall).await, &footer, &person(1), "Footer").await.unwrap();
        let listed = comments::list(w.db, w.project.id, "feat", Some(("page", "")), true).await.unwrap();
        let header_now =
            listed.iter().find(|l| l["id"] == t.pid.to_string()).expect("the header thread follows the branch");
        assert_eq!(header_now["anchor"], serde_json::json!({ "kind": "box", "x": 1.0, "y": 1.0, "w": 6.0, "h": 2.0 }));
        assert_eq!(listed.len(), 2);
        assert_eq!(header_now["started_in_build"], short.number, "it lives on the build it was drawn on");

        // "Compared with: Previous build": B2's image against B1's, as a view (the stored comparison is untouched).
        let tall_snap = snap(&tall).await;
        let (prev_build, prev_snap) = tall_snap.previous_on_branch(w.db, &tall).await.unwrap().expect("B1 came before");
        assert_eq!(prev_build.id, short.id);
        let options = tall.settings(&w.project).diff_options(&tall_snap);
        let against = tall_snap.review_detail_against(w.db, &w.store, &prev_snap, options, 3).await.unwrap();
        assert_eq!(against.pages.len(), 1);
        assert_eq!((against.pages[0].op.as_str(), against.pages[0].state.as_str()), ("changed", "changed"));
        assert_eq!((against.pages[0].base_size, against.pages[0].head_size), (Some([8, 6]), Some([8, 12])));
        assert_eq!(against.pages[0].base_image, prev_snap.source_blob, "the old side is B1's new image");
        assert!(tall_snap.previous_on_branch(w.db, &short).await.unwrap().is_none(), "nothing before B1");

        // B1's open thread still blocks approving the snapshot on B2, naming the build it's on.
        let e = tall.clone().review(w.db, None, &builds::Via::default(), "approve", None).await.unwrap_err();
        assert!(e.to_string().contains(&format!("on build #{}", short.number)), "{e}");
    })
    .await;
}
