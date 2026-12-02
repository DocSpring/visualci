//! Per-snapshot baselines through whole builds: register, process, review, and the next build's comparison.
//!
//! These need the S3-compatible blob store (MinIO on the dev box). Where it can't be reached (CI has none), they print
//! why and pass without running.

use loco_rs::testing::prelude::*;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serial_test::serial;
use visualci_server::{
    app::App,
    blobstore::BlobStore,
    models::{_entities::users, builds, organizations, projects, snapshots},
};

/// A solid-colour PNG.
fn png(rgb: [u8; 3]) -> Vec<u8> {
    png_sized(rgb, 8, 6)
}

fn png_sized(rgb: [u8; 3], width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(width, height, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn png_dotted(rgb: [u8; 3], n: u32) -> Vec<u8> {
    let mut img = image::RgbImage::from_pixel(8, 6, image::Rgb(rgb));
    for i in 0..n {
        img.put_pixel(i % 8, i / 8, image::Rgb([0, 0, 0]));
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

struct World<'a> {
    db: &'a sea_orm::DatabaseConnection,
    store: BlobStore,
    project: projects::Model,
}

enum File {
    Image([u8; 3]),
    /// A screenshot of another size: full-page shots change height.
    Sized([u8; 3], u32, u32),
    /// A solid screenshot with its first `n` pixels black: a change of `n` pixels.
    Dotted([u8; 3], u32),
    Text(&'static str),
}

impl World<'_> {
    /// A finished build of `files`: created, registered, finalized and processed.
    async fn build(
        &self,
        commit: &str,
        branch: &str,
        parents: &[&str],
        env: &str,
        files: &[(&str, File)],
    ) -> builds::Model {
        let mode = if env == "ci" { "ci" } else { "local" };
        let params: builds::CreateParams = serde_json::from_value(serde_json::json!({
            "commit": commit, "branch": branch, "parent_commits": parents, "environment": env, "mode": mode,
        }))
        .unwrap();
        let build = builds::Model::create(self.db, &self.project, &params).await.unwrap();
        let mut list = Vec::new();
        for (name, file) in files {
            let (bytes, kind, content_type) = match file {
                File::Image(rgb) => (png(*rgb), "image", "image/png"),
                File::Sized(rgb, w, h) => (png_sized(*rgb, *w, *h), "image", "image/png"),
                File::Dotted(rgb, n) => (png_dotted(*rgb, *n), "image", "image/png"),
                File::Text(t) => (t.as_bytes().to_vec(), "text", "text/plain"),
            };
            let sha = self.store.put(bytes.clone(), content_type).await.unwrap();
            let blob = visualci_server::models::blobs::Model::register(self.db, &sha, bytes.len() as i64, content_type)
                .await
                .unwrap();
            let mut active = blob.into_active_model();
            active.uploaded_at = Set(Some(chrono::Utc::now().into()));
            active.update(self.db).await.unwrap();
            let fingerprint = match file {
                File::Image(_) | File::Sized(..) | File::Dotted(..) => {
                    visualci_core::image_hash::fingerprint_bytes(&bytes).unwrap()
                }
                File::Text(_) => sha.clone(),
            };
            list.push(
                serde_json::from_value::<snapshots::SnapshotParams>(serde_json::json!({
                    "name": name, "kind": kind, "fingerprint": fingerprint, "sha256": sha, "size": bytes.len(),
                    "content_type": content_type,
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

    async fn states(&self, build: &builds::Model) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = snapshots::Model::for_build(self.db, build.id)
            .await
            .unwrap()
            .into_iter()
            .map(|s| (s.name, s.state))
            .collect();
        out.sort();
        out
    }

    async fn review(&self, build: builds::Model, action: &str, names: &[&str]) -> builds::Model {
        let ids: Vec<i64> = snapshots::Model::for_build(self.db, build.id)
            .await
            .unwrap()
            .into_iter()
            .filter(|s| names.is_empty() || names.contains(&s.name.as_str()))
            .map(|s| s.id)
            .collect();
        build
            .review(self.db, None, &visualci_server::models::builds::Via::default(), action, Some(ids), None)
            .await
            .unwrap()
    }
}

fn st(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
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
        name: Set("owner".to_string()),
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

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const PURPLE: [u8; 3] = [128, 0, 128];

#[tokio::test]
#[serial]
async fn a_removed_screenshot_can_come_back() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let a = w.build("A", "main", &[], "ci", &[("x", File::Image(RED)), ("y", File::Image(GREEN))]).await;
        assert_eq!(a.review_state, "auto_approved");
        let b = w.build("B", "main", &["A"], "ci", &[("y", File::Image(GREEN))]).await;
        assert_eq!(w.states(&b).await, st(&[("x", "removed"), ("y", "unchanged")]));
        let removed =
            snapshots::Model::for_build(w.db, b.id).await.unwrap().into_iter().find(|s| s.name == "x").unwrap();
        assert_eq!(removed.environment, "ci", "a screenshot's removal stays in its environment");
        w.review(b, "approve", &["x"]).await;
        let c = w.build("C", "main", &["B", "A"], "ci", &[("x", File::Image(RED)), ("y", File::Image(GREEN))]).await;
        assert_eq!(w.states(&c).await, st(&[("x", "added"), ("y", "unchanged")]));
        w.review(c, "approve", &["x"]).await;
        let d =
            w.build("D", "main", &["C", "B", "A"], "ci", &[("x", File::Image(RED)), ("y", File::Image(GREEN))]).await;
        assert_eq!(w.states(&d).await, st(&[("x", "unchanged"), ("y", "unchanged")]));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_branch_cut_before_main_changes_keeps_its_own_baseline() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", &[], "ci", &[("x", File::Image(RED)), ("t", File::Text("one\n"))]).await;
        let b = w.build("B", "main", &["A"], "ci", &[("x", File::Image(BLUE)), ("t", File::Text("two\n"))]).await;
        w.review(b, "approve", &[]).await;
        // Cut from A, before B: it still has A's red and "one", so nothing changed on it.
        let f = w.build("F", "feature", &["A"], "ci", &[("x", File::Image(RED)), ("t", File::Text("one\n"))]).await;
        assert_eq!(w.states(&f).await, st(&[("t", "unchanged"), ("x", "unchanged")]));
        assert_eq!(f.base_build_id, Some(builds::Model::find_by_number(w.db, w.project.id, 1).await.unwrap().id));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn approvals_stick_per_snapshot_and_rejecting_withdraws_them() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let all = |c: [u8; 3]| {
            vec![("a", File::Image(c)), ("b", File::Image(c)), ("c", File::Image(c)), ("d", File::Image(c))]
        };
        w.build("A", "main", &[], "ci", &all(RED)).await;
        let b = w.build("B", "main", &["A"], "ci", &all(BLUE)).await;
        let b = w.review(b, "approve", &["a", "b", "c"]).await;
        assert_eq!(b.review_state, "pending");
        let c = w.build("C", "main", &["B", "A"], "ci", &all(BLUE)).await;
        assert_eq!(
            w.states(&c).await,
            st(&[("a", "unchanged"), ("b", "unchanged"), ("c", "unchanged"), ("d", "changed")])
        );
        // Rejecting b after approving it: the next build shows b's change again.
        let b = builds::Model::find_by_id(w.db, b.id).await.unwrap();
        w.review(b, "reject", &["b"]).await;
        let d = w.build("D", "main", &["B", "A"], "ci", &all(BLUE)).await;
        assert_eq!(
            w.states(&d).await,
            st(&[("a", "unchanged"), ("b", "changed"), ("c", "unchanged"), ("d", "changed")])
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn local_approvals_count_on_their_own_branch_only() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", &[], "ci", &[("t", File::Text("one\n")), ("s", File::Image(RED))]).await;
        // A laptop on `feature` changes the text and the screenshot, and approves both.
        let l = w
            .build("L", "feature", &["A"], "local-linux", &[("t", File::Text("two\n")), ("s", File::Image(PURPLE))])
            .await;
        assert_eq!(l.review_state, "pending", "a local run's changes wait for review");
        w.review(l, "approve", &[]).await;
        // CI on `feature` picks up the text through the branch; CI's own screenshot set is untouched.
        let f =
            w.build("F", "feature", &["L", "A"], "ci", &[("t", File::Text("two\n")), ("s", File::Image(RED))]).await;
        assert_eq!(w.states(&f).await, st(&[("s", "unchanged"), ("t", "unchanged")]));
        // Another branch whose history includes the laptop's commit doesn't.
        let g = w.build("G", "other", &["L", "A"], "ci", &[("t", File::Text("two\n")), ("s", File::Image(RED))]).await;
        assert_eq!(w.states(&g).await, st(&[("s", "unchanged"), ("t", "changed")]));
        // The laptop's next run matches its own approval; CI's red still passes there as an exact match.
        let l2 = w
            .build("L2", "feature", &["L", "A"], "local-linux", &[("t", File::Text("two\n")), ("s", File::Image(RED))])
            .await;
        assert_eq!(w.states(&l2).await, st(&[("s", "unchanged"), ("t", "unchanged")]));
        let s = snapshots::Model::for_build(w.db, l2.id).await.unwrap().into_iter().find(|s| s.name == "s").unwrap();
        assert_eq!(s.matched_environment.as_deref(), Some("ci"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_chain_of_unreviewed_builds_never_hides_the_last_approval() {
    request::<App, _, _>(|_request, ctx| async move {
        use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
        let Some(w) = world(&ctx).await else { return };
        let files = || vec![("x", File::Image(RED)), ("t", File::Text("one\n"))];
        let a = w.build("A", "main", &[], "ci", &files()).await;
        assert_eq!(a.review_state, "auto_approved");
        // B is left pending with every snapshot "added" (what a build without a usable anchor looked like).
        let b = w.build("B", "main", &["A"], "ci", &files()).await;
        for s in snapshots::Model::for_build(w.db, b.id).await.unwrap() {
            let mut active = s.into_active_model();
            active.state = Set("added".to_string());
            active.review = Set(None);
            active.update(w.db).await.unwrap();
        }
        let mut active = b.into_active_model();
        active.review_state = Set("pending".to_string());
        active.conclusion = Set(Some("changes".to_string()));
        active.update(w.db).await.unwrap();
        // The next builds look past B to A's approval.
        let c = w.build("C", "main", &["B", "A"], "ci", &files()).await;
        assert_eq!(w.states(&c).await, st(&[("t", "unchanged"), ("x", "unchanged")]));
        let d = w.build("D", "main", &["C", "B", "A"], "ci", &files()).await;
        assert_eq!(w.states(&d).await, st(&[("t", "unchanged"), ("x", "unchanged")]));
        // A snapshot that was added and never approved is still new.
        let e = w
            .build(
                "E",
                "main",
                &["D", "C", "B", "A"],
                "ci",
                &[("x", File::Image(RED)), ("t", File::Text("one\n")), ("n", File::Image(BLUE))],
            )
            .await;
        assert_eq!(w.states(&e).await, st(&[("n", "added"), ("t", "unchanged"), ("x", "unchanged")]));
        let f = w
            .build(
                "F",
                "main",
                &["E", "D", "C", "B", "A"],
                "ci",
                &[("x", File::Image(RED)), ("t", File::Text("one\n")), ("n", File::Image(BLUE))],
            )
            .await;
        assert_eq!(w.states(&f).await, st(&[("n", "added"), ("t", "unchanged"), ("x", "unchanged")]));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn one_worker_at_a_time_holds_a_builds_lock() {
    request::<App, _, _>(|_request, ctx| async move {
        let db = ctx.db.clone();
        let first = builds::Model::lock(&db, 42).await.unwrap();
        let db2 = db.clone();
        let second = tokio::spawn(async move { builds::Model::lock(&db2, 42).await.unwrap() });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(!second.is_finished(), "the second lock waits while the first is held");
        // Another build's lock doesn't wait.
        let other = tokio::time::timeout(std::time::Duration::from_secs(2), builds::Model::lock(&db, 43)).await;
        assert!(other.is_ok());
        first.commit().await.unwrap();
        let second = tokio::time::timeout(std::time::Duration::from_secs(5), second).await.unwrap().unwrap();
        second.commit().await.unwrap();
        other.unwrap().unwrap().commit().await.unwrap();
    })
    .await;
}

#[tokio::test]
#[serial]
async fn pruning_a_suite_drops_imported_builds_and_what_they_carried_forward() {
    request::<App, _, _>(|_request, ctx| async move {
        use loco_rs::task::{Task, Vars};
        let Some(w) = world(&ctx).await else { return };
        // An import with its own names, then a subset build of CI's names, which carries the import's forward.
        w.build("A", "main", &[], "ci", &[("old", File::Text("x\n"))]).await;
        let params: builds::CreateParams = serde_json::from_value(serde_json::json!({
            "commit": "B", "branch": "main", "parent_commits": ["A"], "subset": true,
        }))
        .unwrap();
        let b = builds::Model::create(w.db, &w.project, &params).await.unwrap();
        let sha = w.store.put(b"new\n".to_vec(), "text/plain").await.unwrap();
        let blob = visualci_server::models::blobs::Model::register(w.db, &sha, 4, "text/plain").await.unwrap();
        let mut active = blob.into_active_model();
        active.uploaded_at = Set(Some(chrono::Utc::now().into()));
        active.update(w.db).await.unwrap();
        let new = serde_json::from_value::<snapshots::SnapshotParams>(serde_json::json!({
            "name": "new", "kind": "text", "fingerprint": sha, "sha256": sha, "size": 4, "content_type": "text/plain",
        }))
        .unwrap();
        b.register_snapshots(w.db, &w.project, "test", &[new]).await.unwrap();
        let b = b.finalize_shard(w.db, None, false).await.unwrap();
        let id = b.id;
        assert!(b.process(w.db, &w.store, "test").await.unwrap());
        let b = builds::Model::find_by_id(w.db, id).await.unwrap();
        assert_eq!(w.states(&b).await, st(&[("new", "added"), ("old", "unchanged")]));

        let org = organizations::Model::find_by_id(w.db, w.project.organization_id).await.unwrap();
        let vars = Vars::from_cli_args(vec![
            ("project".into(), format!("{}/{}", org.slug, w.project.slug)),
            ("suite".into(), "default".into()),
            ("before".into(), b.number.to_string()),
        ]);
        visualci_server::tasks::project_prune_suite::ProjectPruneSuite.run(&ctx, &vars).await.unwrap();
        assert!(builds::Model::find_by_number(w.db, w.project.id, 1).await.is_err(), "the import is gone");
        assert_eq!(w.states(&b).await, st(&[("new", "added")]), "nothing carried forward from it");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_builds_summary_line_says_what_changed_without_a_model() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", &[], "ci", &[("x", File::Image(RED)), ("t", File::Text("one\ntwo\n"))]).await;
        let b = w
            .build(
                "B",
                "main",
                &["A"],
                "ci",
                &[("x", File::Image(BLUE)), ("t", File::Text("one\nthree\n")), ("n", File::Image(GREEN))],
            )
            .await;
        let line = visualci_server::summary::summary_line(w.db, &b).await.unwrap().unwrap();
        assert_eq!(line, "t: +1 −1 lines; x: changed (1 region); 1 added");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_squash_merged_pull_requests_approvals_count_on_main() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", &[], "ci", &[("x", File::Image(RED))]).await;
        // The pull request adds n and it's approved there.
        let f = w.build("F", "feature", &["A"], "ci", &[("x", File::Image(RED)), ("n", File::Image(BLUE))]).await;
        assert_eq!(w.states(&f).await, st(&[("n", "added"), ("x", "unchanged")]));
        w.review(f, "approve", &["n"]).await;
        // Squash-merged: main's commit doesn't descend from the pull request's.
        let m = w.build("M", "main", &["A"], "ci", &[("x", File::Image(RED)), ("n", File::Image(BLUE))]).await;
        assert_eq!(w.states(&m).await, st(&[("n", "unchanged"), ("x", "unchanged")]));
        // A real change after it is a change against what was approved, not "added".
        let m2 = w.build("M2", "main", &["M", "A"], "ci", &[("x", File::Image(RED)), ("n", File::Image(GREEN))]).await;
        assert_eq!(w.states(&m2).await, st(&[("n", "changed"), ("x", "unchanged")]));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_base_recorded_on_another_branch_is_not_followed() {
    request::<App, _, _>(|_request, ctx| async move {
        use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
        let Some(w) = world(&ctx).await else { return };
        let h = w.build("H", "host-check", &[], "ci", &[("h", File::Text("host\n"))]).await;
        // A main build left pending with everything added and a base on the other branch (what an older version did).
        let m1 = w.build("M1", "main", &[], "ci", &[("x", File::Image(RED))]).await;
        for s in snapshots::Model::for_build(w.db, m1.id).await.unwrap() {
            let mut active = s.into_active_model();
            active.state = Set("added".to_string());
            active.review = Set(None);
            active.update(w.db).await.unwrap();
        }
        let mut active = m1.into_active_model();
        active.review_state = Set("pending".to_string());
        active.base_build_id = Set(Some(h.id));
        active.update(w.db).await.unwrap();
        let m2 = w.build("M2", "main", &["M1"], "ci", &[("x", File::Image(RED))]).await;
        let states = w.states(&m2).await;
        assert!(
            !states.iter().any(|(n, _)| n == "h"),
            "the other branch's snapshot isn't expected on main: {states:?}"
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_merged_pull_requests_approved_changes_become_mains_baseline_until_main_moves_on() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", &[], "ci", &[("x", File::Image(RED))]).await;
        // The pull request changes x, and the change is approved there.
        let f = w.build("F", "feature", &["A"], "ci", &[("x", File::Image(GREEN))]).await;
        assert_eq!(w.states(&f).await, st(&[("x", "changed")]));
        w.review(f, "approve", &[]).await;

        // Squash-merged as M: M doesn't descend from F. GitHub's webhook records the merge.
        let recorded =
            visualci_server::models::baselines::record_merge(w.db, w.project.id, "feature", "main", "M").await.unwrap();
        assert_eq!(recorded, 1);
        let again =
            visualci_server::models::baselines::record_merge(w.db, w.project.id, "feature", "main", "M").await.unwrap();
        assert_eq!(again, 0, "a repeated webhook records nothing");
        let m = w.build("M", "main", &["A"], "ci", &[("x", File::Image(GREEN))]).await;
        assert_eq!(w.states(&m).await, st(&[("x", "unchanged")]));

        // Main moves on and approves another change: the older merged approval doesn't come back.
        let m2 = w.build("M2", "main", &["M", "A"], "ci", &[("x", File::Image(BLUE))]).await;
        assert_eq!(w.states(&m2).await, st(&[("x", "changed")]));
        w.review(m2, "approve", &[]).await;
        let m3 = w.build("M3", "main", &["M2", "M", "A"], "ci", &[("x", File::Image(BLUE))]).await;
        assert_eq!(w.states(&m3).await, st(&[("x", "unchanged")]));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_build_sent_no_snapshots_fails_unless_it_may_be_empty() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let first = w.build("A", "main", &[], "ci", &[]).await;
        assert_eq!(first.conclusion.as_deref(), Some("failed"), "an empty first build doesn't become the baseline");
        assert_eq!(first.error.as_deref(), Some(builds::EMPTY_BUILD));
        let a = w.build("B", "main", &["A"], "ci", &[("x", File::Image(RED))]).await;
        assert_eq!(a.review_state, "auto_approved", "the first build with snapshots becomes the baseline");
        // An upload that found nothing would otherwise show every snapshot as removed.
        let b = w.build("C", "main", &["B", "A"], "ci", &[]).await;
        assert_eq!(b.conclusion.as_deref(), Some("failed"));
        assert_eq!(b.error.as_deref(), Some(builds::EMPTY_BUILD));

        // Finalized with allow_empty, it's an ordinary build.
        let params: builds::CreateParams = serde_json::from_value(serde_json::json!({
            "commit": "D", "branch": "main", "parent_commits": ["B", "A"],
        }))
        .unwrap();
        let build = builds::Model::create(w.db, &w.project, &params).await.unwrap();
        let build = build.finalize_shard(w.db, None, true).await.unwrap();
        let id = build.id;
        assert!(build.process(w.db, &w.store, "test").await.unwrap());
        let d = builds::Model::find_by_id(w.db, id).await.unwrap();
        assert_ne!(d.conclusion.as_deref(), Some("failed"), "{:?}", d.error);
        assert!(d.error.is_none());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn approving_a_build_supersedes_the_older_pending_builds_it_covers() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", &[], "ci", &[("x", File::Image(RED))]).await;
        let b = w.build("B", "main", &["A"], "ci", &[("x", File::Image(GREEN))]).await;
        let c = w.build("C", "main", &["B", "A"], "ci", &[("x", File::Image(BLUE))]).await;
        // Another branch, off A: not on D's history.
        let f = w.build("F", "feature", &["A"], "ci", &[("x", File::Image(PURPLE))]).await;
        let d = w.build("D", "main", &["C", "B", "A"], "ci", &[("x", File::Image(PURPLE))]).await;
        // Newer than D.
        let e = w.build("E", "main", &["D", "C", "B", "A"], "ci", &[("x", File::Image(GREEN))]).await;
        for p in [&b, &c, &f, &d, &e] {
            assert_eq!(p.review_state, "pending", "build {}", p.commit_sha);
        }

        let d = w.review(d, "approve", &["x"]).await;
        assert_eq!(d.review_state, "approved");
        let superseded = d.supersede_older(w.db).await.unwrap();
        assert_eq!(superseded.len(), 2, "B and C");
        let state = |b: &builds::Model| {
            let id = b.id;
            async move { builds::Model::find_by_id(w.db, id).await.unwrap() }
        };
        for p in [&b, &c] {
            let p = state(p).await;
            assert_eq!(p.review_state, "superseded");
            assert_eq!(p.superseded_by_build_id, Some(d.id));
        }
        assert_eq!(state(&f).await.review_state, "pending", "another branch");
        assert_eq!(state(&e).await.review_state, "pending", "a newer build");
        assert!(d.supersede_older(w.db).await.unwrap().is_empty(), "nothing twice");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_resized_screenshot_reports_both_sizes_and_a_diff_over_the_larger_canvas() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", &[], "ci", &[("home", File::Sized(RED, 8, 6))]).await;
        let b = w.build("B", "main", &["A"], "ci", &[("home", File::Sized(RED, 8, 9))]).await;
        let snapshot =
            snapshots::Model::for_build(w.db, b.id).await.unwrap().into_iter().find(|s| s.name == "home").unwrap();
        assert_eq!(snapshot.state, "changed");
        let detail = snapshot.review_detail(w.db, &w.store, 3).await.unwrap();
        let page = &detail.pages[0];
        assert_eq!(page.base_size, Some([8, 6]));
        assert_eq!(page.head_size, Some([8, 9]));
        let diff = page.diff.as_ref().unwrap();
        assert!(diff.size_changed);
        assert_eq!((diff.width, diff.height), (8, 9), "the diff covers the larger canvas");
        assert!(page.overlay_url.is_some(), "an overlay to show in Diff mode");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn review_order_puts_the_largest_change_first_then_added_and_removed() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build(
            "A",
            "main",
            &[],
            "ci",
            &[
                ("a", File::Image(RED)),
                ("b", File::Image(RED)),
                ("r", File::Image(RED)),
                ("t", File::Text("one\ntwo\nthree\nfour\n")),
            ],
        )
        .await;
        let b = w
            .build(
                "B",
                "main",
                &["A"],
                "ci",
                &[
                    ("a", File::Dotted(RED, 1)),
                    ("b", File::Image(GREEN)),
                    ("n", File::Image(BLUE)),
                    ("t", File::Text("one\ntwo\nthree\nfive\n")),
                ],
            )
            .await;
        let sizes = snapshots::change_sizes(w.db, b.id).await.unwrap();
        let mut list = snapshots::Model::for_build(w.db, b.id).await.unwrap();
        let names = |l: &[snapshots::Model]| l.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        // Every pixel of b, half of t's lines (one removed, one added), one pixel of a; then added, then removed.
        snapshots::sort_for_review(&mut list, &sizes, snapshots::ReviewOrder::Change);
        assert_eq!(names(&list), ["b", "t", "a", "n", "r"], "{sizes:?}");
        let size = |name: &str| sizes[&list.iter().find(|s| s.name == name).unwrap().id];
        assert!((size("b").fraction - 1.0).abs() < 1e-9);
        assert_eq!(size("a").amount, 1);
        assert_eq!(size("t").amount, 2);
        snapshots::sort_for_review(&mut list, &sizes, snapshots::ReviewOrder::Name);
        assert_eq!(names(&list), ["a", "b", "n", "r", "t"]);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_version_approved_on_another_branch_is_pointed_out() {
    request::<App, _, _>(|_request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        w.build("A", "main", &[], "ci", &[("x", File::Image(RED)), ("y", File::Image(RED))]).await;
        let b = w.build("B", "feat-1", &["A"], "ci", &[("x", File::Image(GREEN)), ("y", File::Image(RED))]).await;
        let b = w.review(b, "approve", &["x"]).await;
        let c = w.build("C", "feat-2", &["A"], "ci", &[("x", File::Image(GREEN)), ("y", File::Image(BLUE))]).await;
        let found = visualci_server::models::baselines::approved_elsewhere(w.db, c.id).await.unwrap();
        let list = snapshots::Model::for_build(w.db, c.id).await.unwrap();
        let by_name = |name: &str| found.get(&list.iter().find(|s| s.name == name).unwrap().id).cloned();
        // x's new version is exactly what feat-1 approved, so it passes, and says where that approval was; y changed
        // to a version nobody approved.
        assert_eq!(w.states(&c).await, st(&[("x", "unchanged"), ("y", "changed")]));
        let x = by_name("x").expect("x matched feat-1's approval");
        assert_eq!((x.branch.as_str(), x.build), ("feat-1", b.number));
        assert!(by_name("y").is_none());
        // On feat-1 itself, its own approval isn't "elsewhere".
        let own = visualci_server::models::baselines::approved_elsewhere(w.db, b.id).await.unwrap();
        assert!(own.is_empty(), "{own:?}");
    })
    .await;
}

/// Any snapshot can be looked at as it was, unchanged ones too: `get_snapshot` gives an unchanged JSON snapshot's text
/// (`images: head`) and an unchanged screenshot's image.
#[tokio::test]
#[serial]
async fn get_snapshot_shows_unchanged_snapshots_as_they_are() {
    request::<App, _, _>(|request, ctx| async move {
        let Some(w) = world(&ctx).await else { return };
        let json = "{\"orders\": [{\"id\": 1, \"total\": 65}]}\n";
        let files = || [("orders.json", File::Text(json)), ("shot", File::Image(RED))];
        w.build("A", "main", &[], "ci", &files()).await;
        let b = w.build("B", "main", &["A"], "ci", &files()).await;
        assert_eq!(w.states(&b).await, st(&[("orders.json", "unchanged"), ("shot", "unchanged")]));
        let (_, token) =
            visualci_server::models::project_tokens::Model::generate(w.db, w.project.id, "test").await.unwrap();
        let get = |args: serde_json::Value| {
            let request = &request;
            let token = token.clone();
            async move {
                let res = request
                    .post("/mcp")
                    .add_header("authorization", format!("Bearer {token}"))
                    .add_header("accept", "application/json, text/event-stream")
                    .json(&serde_json::json!({
                        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                        "params": { "name": "get_snapshot", "arguments": args },
                    }))
                    .await;
                let body: serde_json::Value = res.json();
                body["result"]["content"].as_array().cloned().unwrap_or_default()
            }
        };
        let text = get(serde_json::json!({ "build": b.number, "name": "orders.json", "images": "head" })).await;
        let all: String = text.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n");
        assert!(all.contains("This build's version:") && all.contains("\"total\": 65"), "{all}");
        let image = get(serde_json::json!({ "build": b.number, "name": "shot", "images": "head" })).await;
        assert!(image.iter().any(|c| c["type"] == "image"), "an unchanged screenshot's image: {image:?}");
    })
    .await;
}
