//! Comment threads: an open thread blocks approving its snapshot until it's resolved (rejecting still works), and
//! threads follow the branch to its newer builds. Also reviewing only a build's added, or only its changed, snapshots,
//! and the flaky hint, for a snapshot that flips back and forth.
//!
//! These need the S3-compatible blob store (MinIO on the dev box). Where it can't be reached (CI has none), they print
//! why and pass without running.

use loco_rs::testing::prelude::*;
use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};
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
        let e = b1.clone().review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap_err();
        assert!(e.to_string().contains("open comment thread"), "approving everything includes x: {e}");
        b1.clone()
            .review(w.db, None, &builds::Via::default(), "approve", ids(w.db, &b1, "y").await, None)
            .await
            .unwrap();
        b1.clone()
            .review(w.db, None, &builds::Via::default(), "reject", ids(w.db, &b1, "x").await, None)
            .await
            .unwrap();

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
        b2.clone()
            .review(w.db, None, &builds::Via::default(), "approve", ids(w.db, &b2, "x").await, None)
            .await
            .unwrap();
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
        let e = tall.clone().review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap_err();
        assert!(e.to_string().contains(&format!("on build #{}", short.number)), "{e}");
    })
    .await;
}

/// A render is reused only within its project. Renders are found by the fingerprint the client declares, so if they
/// were shared, one account could register another's fingerprint with a PDF of the old pages, and the other's
/// changed document would be compared from it and pass as unchanged.
#[tokio::test]
#[serial]
async fn a_render_is_never_reused_by_another_project() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let fingerprint = "f".repeat(64);
        let doc = |bytes: &[u8], sha: &str| {
            serde_json::from_value::<snapshots::SnapshotParams>(serde_json::json!({
                "name": "invoice.pdf", "kind": "document", "sha256": sha, "size": bytes.len(),
                "content_type": "application/pdf", "fingerprint": fingerprint,
            }))
            .unwrap()
        };
        let params: builds::CreateParams = serde_json::from_value(serde_json::json!({
            "commit": "A", "branch": "main", "parent_commits": [], "environment": "ci", "mode": "ci",
        }))
        .unwrap();

        // The attacker's project: their PDF under the victim's fingerprint, rendered (queued) at finalize.
        let theirs = b"%PDF-1.4 the old pages".to_vec();
        let sha = w.store.put(theirs.clone(), "application/pdf").await.unwrap();
        visualci_server::models::blobs::Model::register(w.db, &sha, theirs.len() as i64, "application/pdf")
            .await
            .unwrap();
        let build = builds::Model::create(w.db, &w.project, &params).await.unwrap();
        build.register_snapshots(w.db, &w.project, "test", &[doc(&theirs, &sha)]).await.unwrap();
        let build = build.finalize_shard(w.db, None, false).await.unwrap();
        build.process(w.db, &w.store, "test").await.unwrap();

        // The victim's project, in another organization, sends its own PDF with that fingerprint.
        let other_org = organizations::Model::create_with_admin(
            w.db,
            &format!("other-{}", &uuid::Uuid::new_v4().to_string()[..8]),
            "Other",
            users::Entity::find().one(w.db).await.unwrap().unwrap().id,
        )
        .await
        .unwrap();
        let victim = projects::Model::create(w.db, other_org.id, "web", "Web").await.unwrap();
        let mine = b"%PDF-1.4 the new pages".to_vec();
        let mine_sha = visualci_core::sha256_hex(&mine);
        let build = builds::Model::create(w.db, &victim, &params).await.unwrap();
        let r = build.register_snapshots(w.db, &victim, "test", &[doc(&mine, &mine_sha)]).await.unwrap();
        assert!(r[0].needs_upload, "its own PDF is asked for, not the other project's render reused");
    })
    .await;
}

/// Blobs are stored under the SHA-256 the client declares, and shared by everyone who sends the same bytes. Bytes
/// that don't match are never confirmed or read back: otherwise one account could put its file under another's hash
/// (before, or within the hour its upload link lasts after) and have it compared instead.
#[tokio::test]
#[serial]
async fn a_blob_whose_bytes_do_not_match_its_hash_is_never_used() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let claimed = visualci_core::sha256_hex(format!("the real file {}", uuid::Uuid::new_v4()).as_bytes());
        visualci_server::models::blobs::Model::register(w.db, &claimed, 13, "text/plain").await.unwrap();
        let put = reqwest::Client::new().put(w.store.upload_url(&claimed)).body("forged bytes").send().await.unwrap();
        assert!(put.status().is_success(), "{}", put.status());

        let missing =
            visualci_server::models::blobs::Model::confirm_uploads(w.db, &w.store, std::slice::from_ref(&claimed))
                .await
                .unwrap();
        assert_eq!(missing, vec![claimed.clone()], "not confirmed");
        assert!(w.store.get(&claimed).await.is_err(), "and never read back");
    })
    .await;
}

/// Whoever registers a hash first declares its size, so the size a blob is confirmed with is its real one: a false
/// size can't stop the real owner's upload, and a size no snapshot can have is refused at registration.
#[tokio::test]
#[serial]
async fn a_blob_is_confirmed_with_its_real_size() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let bytes = format!("twenty-odd real bytes {}", uuid::Uuid::new_v4()).into_bytes();
        let sha = visualci_core::sha256_hex(&bytes);
        visualci_server::models::blobs::Model::register(w.db, &sha, 1, "text/plain").await.unwrap();
        let put = reqwest::Client::new().put(w.store.upload_url(&sha)).body(bytes.clone()).send().await.unwrap();
        assert!(put.status().is_success());
        let missing =
            visualci_server::models::blobs::Model::confirm_uploads(w.db, &w.store, std::slice::from_ref(&sha)).await.unwrap();
        assert!(missing.is_empty(), "the real upload is confirmed despite the false size");
        let blob = visualci_server::models::blobs::Model::find(w.db, &sha).await.unwrap().unwrap();
        assert_eq!(blob.size, bytes.len() as i64);

        for size in [0_i64, 65 * 1024 * 1024] {
            let params: snapshots::SnapshotParams = serde_json::from_value(serde_json::json!({
                "name": "x", "kind": "text", "sha256": sha, "fingerprint": sha, "size": size, "content_type": "text/plain",
            }))
            .unwrap();
            assert!(params.validate().unwrap_err().contains("size"), "{size}");
        }
    })
    .await;
}

/// A snapshot whose image flips back and forth over a branch's builds is flagged flaky; one that changes steadily,
/// or flips on another branch, isn't.
#[tokio::test]
#[serial]
async fn a_snapshot_that_flips_back_and_forth_is_flagged_flaky() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", None, &[], &[("x", png(RED)), ("y", png(RED))]).await;
        let flips = [RED, BLUE, RED, BLUE];
        let steady = [GREEN, BLUE, PURPLE, png_color(10)];
        let mut last = None;
        for (i, (f, s)) in flips.iter().zip(steady.iter()).enumerate() {
            let commit = format!("F{i}");
            last = Some(w.build(&commit, "feat", Some(5), &["A"], &[("x", png(*f)), ("y", png(*s))]).await);
        }
        let last = last.unwrap();
        let flaky = snapshots::Model::flaky_in(w.db, &last).await.unwrap();
        assert!(flaky.contains(&("x".to_string(), String::new())), "x went red, blue, red, blue: {flaky:?}");
        assert!(!flaky.contains(&("y".to_string(), String::new())), "y changed every build but never came back");

        // main has only one build: nothing to go on.
        let main = w.build("B", "main", None, &["A"], &[("x", png(BLUE)), ("y", png(RED))]).await;
        assert!(snapshots::Model::flaky_in(w.db, &main).await.unwrap().is_empty());
    })
    .await;
}

/// A build that runs its organization out of credits while it processes stops there: it fails with the
/// out-of-credits reason, and the renders it queued that nothing else needs are dropped, instead of drawing every page
/// of a large build on credit the organization doesn't have.
#[tokio::test]
#[serial]
async fn a_build_that_runs_out_of_credits_while_processing_stops() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        // The organization has used this month's allowance.
        visualci_server::models::organizations::Model::spend(
            w.db,
            w.project.organization_id,
            1_000_000,
            "build",
            None,
            None,
        )
        .await
        .unwrap();
        let pdf = format!("%PDF-1.4 {}", uuid::Uuid::new_v4()).into_bytes();
        let sha = w.store.put(pdf.clone(), "application/pdf").await.unwrap();
        visualci_server::models::blobs::Model::register(w.db, &sha, pdf.len() as i64, "application/pdf").await.unwrap();
        let params: builds::CreateParams = serde_json::from_value(serde_json::json!({
            "commit": "A", "branch": "main", "parent_commits": [], "environment": "ci", "mode": "ci",
        }))
        .unwrap();
        let build = builds::Model::create(w.db, &w.project, &params).await.unwrap();
        let doc: snapshots::SnapshotParams = serde_json::from_value(serde_json::json!({
            "name": "invoice.pdf", "kind": "document", "sha256": sha, "size": pdf.len(),
            "content_type": "application/pdf", "fingerprint": visualci_core::sha256_hex(&pdf),
        }))
        .unwrap();
        build.register_snapshots(w.db, &w.project, "test", &[doc]).await.unwrap();
        let build = build.finalize_shard(w.db, None, false).await.unwrap();
        let id = build.id;
        assert!(!build.process(w.db, &w.store, "test").await.unwrap(), "waiting for its render");
        let build = builds::Model::find_by_id(w.db, id).await.unwrap();

        let build = build.charge_or_stop(&ctx).await.unwrap();
        assert_eq!(build.state, "failed");
        assert_eq!(build.error_code.as_deref(), Some("out_of_credits"));
        let snapshot = snapshots::Model::for_build(w.db, id).await.unwrap().remove(0);
        let render =
            visualci_server::models::renders::Model::find_by_id(w.db, snapshot.render_id.unwrap()).await.unwrap();
        assert_eq!(render.state, "failed", "its queued render isn't drawn");
    })
    .await;
}

/// `only` picks a build's added, or its changed, snapshots, and a review of them leaves the others waiting.
#[tokio::test]
#[serial]
async fn a_review_can_take_only_the_added_or_only_the_changed_snapshots() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let a = w.build("A", "main", None, &[], &[("x", png(RED)), ("y", png(GREEN))]).await;
        a.review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        let b = w.build("B", "main", None, &["A"], &[("x", png(BLUE)), ("y", png(GREEN)), ("z", png(RED))]).await;
        let name_of = |ids: Vec<i64>| async move {
            let all = snapshots::Model::for_build(w.db, b.id).await.unwrap();
            all.into_iter().filter(|s| ids.contains(&s.id)).map(|s| s.name).collect::<Vec<_>>()
        };
        let added = snapshots::Model::picked_by(w.db, b.id, "added").await.unwrap();
        assert_eq!(name_of(added.clone()).await, vec!["z"]);
        let changed = snapshots::Model::picked_by(w.db, b.id, "changed").await.unwrap();
        assert_eq!(name_of(changed).await, vec!["x"]);
        let e = snapshots::Model::picked_by(w.db, b.id, "removed").await.unwrap_err();
        assert!(e.to_string().contains("added, changed or matching"), "{e}");

        b.clone().review(w.db, None, &builds::Via::default(), "approve", Some(added), None).await.unwrap();
        let review_of = |name: &'static str| async move {
            let all = snapshots::Model::for_build(w.db, b.id).await.unwrap();
            all.into_iter().find(|s| s.name == name).unwrap().review
        };
        assert_eq!(review_of("z").await.as_deref(), Some("approved"));
        assert_eq!(review_of("x").await, None, "the changed snapshot still waits");

        let c = w.build("C", "main", None, &["B"], &[("x", png(PURPLE)), ("y", png(GREEN))]).await;
        let e = snapshots::Model::picked_by(w.db, c.id, "added").await.unwrap_err();
        assert!(e.to_string().contains("no added snapshots"), "{e}");
    })
    .await;
}

/// A review says who made it and how, and keeps its note: an agent for its person never reads as the person's own
/// review, and an "approved on main" names the agent too (sc-8769).
#[tokio::test]
#[serial]
async fn a_review_says_who_made_it_and_keeps_its_note() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let a = w.build("A", "main", None, &[], &[("x", png(RED))]).await;
        a.review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        let b = w.build("B", "feat", Some(7), &["A"], &[("x", png(BLUE))]).await;
        let via = builds::Via {
            source: "oauth",
            client: Some("Claude Code".into()),
            agent: Some("claude-code 2.1".into()),
            token: None,
        };
        let person = {
            use sea_orm::QueryOrder;
            users::Entity::find().order_by_desc(users::Column::Id).one(w.db).await.unwrap().unwrap()
        };
        b.clone()
            .review(w.db, Some(person.id), &via, "approve", None, Some("  The blue one, as asked.  "))
            .await
            .unwrap();
        let shown = visualci_server::models::reviews::shown(w.db, b.id, 5).await.unwrap();
        assert_eq!(shown[0].by, format!("Claude Code for {}", person.name));
        assert_eq!(shown[0].note.as_deref(), Some("The blue one, as asked."));
        assert_eq!(shown[0].line(), format!("approved by Claude Code for {}", person.name));

        // The same image on another branch: "approved in PR #7 by Claude Code for …".
        let c = w.build("C", "other", None, &["A"], &[("x", png(BLUE))]).await;
        let elsewhere = visualci_server::models::baselines::approved_elsewhere(w.db, c.id).await.unwrap();
        let e = elsewhere.values().next().expect("approved elsewhere");
        assert_eq!(e.approved_by.as_deref(), Some(format!("Claude Code for {}", person.name).as_str()));
    })
    .await;
}

/// A white page with coloured boxes painted on it: (x, y, width, height, colour).
fn page_with(boxes: &[(u32, u32, u32, u32, [u8; 3])]) -> Vec<u8> {
    let mut img = image::RgbImage::from_pixel(256, 128, image::Rgb([255, 255, 255]));
    for &(x, y, w, h, c) in boxes {
        for yy in y..y + h {
            for xx in x..x + w {
                img.put_pixel(xx, yy, image::Rgb(c));
            }
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Two pull requests change different parts of one screen and merge separately. After both, the screen is one
/// neither showed, so main's next build shows a change; but that change is exactly PR 1's approved one, and it says
/// so ("matches PR #1's approved change"), and `only: "matching"` approves it (sc-8785).
#[tokio::test]
#[serial]
async fn a_change_made_of_another_prs_approved_change_says_so() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let left = (16, 16, 32, 32, RED);
        let right = (192, 64, 32, 32, BLUE);
        let a = w.build("A", "main", None, &[], &[("x", page_with(&[]))]).await;
        a.review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        // PR 1 paints the left box, PR 2 the right one; each is approved and merged.
        let p1 = w.build("P1", "one", Some(1), &["A"], &[("x", page_with(&[left]))]).await;
        p1.clone().review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        let p2 = w.build("P2", "two", Some(2), &["A"], &[("x", page_with(&[right]))]).await;
        p2.review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        visualci_server::models::baselines::record_merge(w.db, w.project.id, "one", "main", "M1").await.unwrap();
        visualci_server::models::baselines::record_merge(w.db, w.project.id, "two", "main", "M2").await.unwrap();

        // Main after both merges (M2 is the nearer merge): compared with PR 2's approval, it shows PR 1's box.
        let m = w.build("M3", "main", None, &["M2", "M1", "A"], &[("x", page_with(&[left, right]))]).await;
        let x = snapshots::Model::for_build(w.db, m.id).await.unwrap().into_iter().find(|s| s.name == "x").unwrap();
        assert_eq!(x.state, "changed");
        assert_eq!(x.matches_build_id, Some(p1.id), "the change is PR 1's approved one");
        let labels = visualci_server::models::matching::of_build(w.db, m.id).await.unwrap();
        assert_eq!(labels[&x.id].label, "matches PR #1's approved change");
        let picked = snapshots::Model::picked_by(w.db, m.id, "matching").await.unwrap();
        assert_eq!(picked, vec![x.id]);

        // A change that's only partly someone else's doesn't match.
        let other = (100, 40, 32, 32, GREEN);
        let n = w.build("M4", "main", None, &["M2", "M1", "A"], &[("x", page_with(&[left, right, other]))]).await;
        let x = snapshots::Model::for_build(w.db, n.id).await.unwrap().into_iter().find(|s| s.name == "x").unwrap();
        assert_eq!(x.state, "changed");
        assert_eq!(x.matches_build_id, None);
        let e = snapshots::Model::picked_by(w.db, n.id, "matching").await.unwrap_err();
        assert!(e.to_string().contains("no changes that match"), "{e}");
    })
    .await;
}

/// A pull request built on top of an unreviewed main build shows main's changes too. Those that are exactly main's
/// unreviewed change are marked as main's, with "N changes are already on main and unreviewed (build #N)"; the pull
/// request's own changes aren't (sc-8770).
#[tokio::test]
#[serial]
async fn a_pr_build_says_which_changes_are_mains_unreviewed_ones() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let a = w.build("A", "main", None, &[], &[("x", png(RED)), ("y", png(RED))]).await;
        a.review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        // Main changes x, and nobody reviews it.
        let m = w.build("M", "main", None, &["A"], &[("x", png(BLUE)), ("y", png(RED))]).await;
        assert_eq!(m.review_state, "pending");
        // A pull request on top of it changes y.
        let p = w.build("P", "feat", Some(9), &["M", "A"], &[("x", png(BLUE)), ("y", png(GREEN))]).await;
        let list = snapshots::Model::for_build(w.db, p.id).await.unwrap();
        let id = |n: &str| list.iter().find(|s| s.name == n).unwrap().id;
        assert!(list.iter().all(|s| s.state == "changed"), "both show as changed against the approved baseline");
        let i = visualci_server::models::inherited::of_build(w.db, &p, &w.project).await.unwrap().expect("inherited");
        assert_eq!(i.build, m.number);
        assert!(i.snapshot_ids.contains(&id("x")) && !i.snapshot_ids.contains(&id("y")), "{i:?}");
        assert_eq!(i.note(), format!("1 change is already on main and unreviewed (build #{})", m.number));

        // Once main's build is reviewed, nothing is inherited any more.
        m.review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        assert!(visualci_server::models::inherited::of_build(w.db, &p, &w.project).await.unwrap().is_none());
    })
    .await;
}

/// A merged pull request's approvals count only for builds whose history has the merge. A main build of an older
/// commit, built after the merge (main's CI runs late), and a pull request built on top of it, don't show the merge's
/// new snapshot as removed; the merge commit's own build finds it approved (sc-8806: main's #122 and PR 27's #123
/// showed PR 25's slider screenshots removed).
#[tokio::test]
#[serial]
async fn a_merge_does_not_leak_into_older_builds_of_its_base_branch() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let a = w.build("A", "main", None, &[], &[("x", png(RED))]).await;
        a.review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        // PR 1 adds y; it's approved and merged at M1.
        let p1 = w.build("P1", "one", Some(1), &["A"], &[("x", png(RED)), ("y", png(BLUE))]).await;
        p1.review(w.db, None, &builds::Via::default(), "approve", None, None).await.unwrap();
        visualci_server::models::baselines::record_merge(w.db, w.project.id, "one", "main", "M1").await.unwrap();

        let states = |b: builds::Model| async move {
            snapshots::Model::for_build(w.db, b.id)
                .await
                .unwrap()
                .into_iter()
                .map(|s| (s.name, s.state))
                .collect::<Vec<_>>()
        };
        // Main's build of an older commit, B (before the merge), processed after it.
        let b = w.build("B", "main", None, &["A"], &[("x", png(RED))]).await;
        assert_eq!(states(b).await, vec![("x".to_string(), "unchanged".to_string())], "y isn't B's to remove");
        // A pull request on top of B.
        let q = w.build("Q", "two", Some(2), &["B", "A"], &[("x", png(RED))]).await;
        assert_eq!(states(q).await, vec![("x".to_string(), "unchanged".to_string())]);
        // The merge commit's own build: y as PR 1 approved it.
        let m = w.build("M1", "main", None, &["B", "A"], &[("x", png(RED)), ("y", png(BLUE))]).await;
        let mut got = states(m).await;
        got.sort();
        assert_eq!(got, vec![("x".to_string(), "unchanged".to_string()), ("y".to_string(), "unchanged".to_string())]);
    })
    .await;
}

fn png_color(v: u8) -> [u8; 3] {
    [v, v, v]
}
