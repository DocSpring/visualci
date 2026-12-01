//! Retention deletes the images nothing needs and keeps current baselines, recent builds and what they use.

use loco_rs::prelude::*;
use loco_rs::testing::prelude::boot_test;
use sea_orm::{DbBackend, Statement};
use serial_test::serial;
use visualci_server::{
    app::App,
    blobstore::BlobStore,
    models::{organizations, projects, retention, users},
};

struct World {
    db: DatabaseConnection,
    project: i64,
    tag: String,
}

impl World {
    async fn sql(&self, sql: &str, values: Vec<sea_orm::Value>) -> Option<i64> {
        let row = self
            .db
            .query_one_raw(Statement::from_sql_and_values(DbBackend::Postgres, sql, values))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        row.and_then(|r| r.try_get_by_index::<i64>(0).ok())
    }

    /// A blob's hash for this test run, so runs never share rows.
    fn sha(&self, name: &str) -> String {
        visualci_core::sha256_hex(format!("{}-{name}", self.tag).as_bytes())
    }

    async fn blob(&self, name: &str, age_days: i32) -> String {
        let sha = self.sha(name);
        self.sql(
            "INSERT INTO blobs (sha256, size, content_type, uploaded_at, created_at) \
             VALUES ($1, 1000, 'image/png', now(), now() - make_interval(days => $2)) RETURNING 0::BIGINT",
            vec![sha.clone().into(), age_days.into()],
        )
        .await;
        sha
    }

    async fn build(&self, number: i32, branch: &str, age_days: i32) -> i64 {
        self.sql(
            "INSERT INTO builds (pid, project_id, number, commit_sha, branch, state, conclusion, created_at, \
               completed_at) \
             VALUES (gen_random_uuid(), $1, $2, md5(random()::text), $3, 'completed', 'changes', \
               now() - make_interval(days => $4), now() - make_interval(days => $4)) RETURNING id",
            vec![self.project.into(), number.into(), branch.into(), age_days.into()],
        )
        .await
        .unwrap()
    }

    async fn render(&self, name: &str, source: &str, pages: &[&str], age_days: i32) -> i64 {
        let pages = serde_json::Value::Array(
            pages
                .iter()
                .map(|p| serde_json::json!({"image": p, "image_fingerprint": p, "fingerprint": p, "width": 1, "height": 1}))
                .collect(),
        );
        self.sql(
            "INSERT INTO renders (source_fingerprint, renderer, source_blob, state, pages, created_at) \
             VALUES ($1, 'test', $2, 'done', $3, now() - make_interval(days => $4)) RETURNING id",
            vec![self.sha(name).into(), source.into(), pages.into(), age_days.into()],
        )
        .await
        .unwrap()
    }

    /// A snapshot with one page; `diff` is the overlay of a diff between base and head.
    async fn snapshot(
        &self,
        build: i64,
        name: &str,
        head: &str,
        base: Option<&str>,
        render: Option<i64>,
        overlay: Option<&str>,
    ) -> i64 {
        let id = self
            .sql(
                "INSERT INTO snapshots (pid, build_id, name, kind, source_fingerprint, render_id, state) \
                 VALUES (gen_random_uuid(), $1, $2, 'image', $3, $4, $5) RETURNING id",
                vec![
                    build.into(),
                    name.into(),
                    head.into(),
                    render.into(),
                    if base.is_some() { "changed" } else { "added" }.into(),
                ],
            )
            .await
            .unwrap();
        let diff = match (base, overlay) {
            (Some(base), Some(overlay)) => {
                self.sql(
                    "INSERT INTO diffs (base_image, head_image, options_key, changed_pixels, changed_fraction, \
                       size_changed, result, overlay_blob) \
                     VALUES ($1, $2, 'test', 10, 0.1, false, '{}', $3) RETURNING id",
                    vec![base.into(), head.into(), overlay.into()],
                )
                .await
            }
            _ => None,
        };
        self.sql(
            "INSERT INTO snapshot_pages (snapshot_id, position, op, state, head_index, base_index, head_image, \
               base_image, diff_id) \
             VALUES ($1, 0, $2, $2, 0, $3, $4, $5, $6) RETURNING 0::BIGINT",
            vec![
                id.into(),
                if base.is_some() { "changed" } else { "unchanged" }.into(),
                base.map(|_| 0).into(),
                head.into(),
                base.into(),
                diff.into(),
            ],
        )
        .await;
        id
    }

    async fn baseline(&self, build: i64, snapshot: i64, name: &str, branch: &str) {
        self.sql(
            "INSERT INTO baselines (project_id, build_name, name, branch, commit_sha, build_id, snapshot_id, approval) \
             VALUES ($1, 'default', $2, $3, 'abc', $4, $5, 'review') RETURNING 0::BIGINT",
            vec![self.project.into(), name.into(), branch.into(), build.into(), snapshot.into()],
        )
        .await;
    }

    async fn exists(&self, sha: &str) -> bool {
        self.sql("SELECT count(*) FROM blobs WHERE sha256 = $1", vec![sha.into()]).await == Some(1)
    }
}

async fn world(ctx: &AppContext) -> World {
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
    let project = projects::Model::create(&ctx.db, org.id, "docs", "Docs").await.unwrap();
    World { db: ctx.db.clone(), project: project.id, tag: Uuid::new_v4().to_string() }
}

#[tokio::test]
#[serial]
async fn old_images_go_and_baselines_recent_builds_and_shared_renders_stay() {
    let boot = boot_test::<App>().await.unwrap();
    let w = world(&boot.app_context).await;
    let old = 730;

    // Two years ago on main: "contract" (still the current baseline) and "invoice" (replaced since).
    let contract = w.blob("contract", old).await;
    let contract_pdf = w.blob("contract.pdf", old).await;
    let invoice_old = w.blob("invoice-old", old).await;
    let main_old = w.build(1, "main", old).await;
    let contract_render = w.render("contract", &contract_pdf, &[&contract], old).await;
    let s_contract = w.snapshot(main_old, "contract", &contract, None, Some(contract_render), None).await;
    w.baseline(main_old, s_contract, "contract", "main").await;
    let s_invoice_old = w.snapshot(main_old, "invoice", &invoice_old, None, None, None).await;
    w.baseline(main_old, s_invoice_old, "invoice", "main").await;

    // A year ago on main: a new "invoice". The newest main build.
    let invoice_new = w.blob("invoice-new", 365).await;
    let main_new = w.build(2, "main", 365).await;
    let s_invoice_new = w.snapshot(main_new, "invoice", &invoice_new, None, None, None).await;
    w.baseline(main_new, s_invoice_new, "invoice", "main").await;

    // 200 days ago on a feature branch: a change to "contract", with a diff overlay, and a render it shares with a
    // build from this week.
    let feature_head = w.blob("feature-head", 200).await;
    let overlay = w.blob("overlay", 200).await;
    let shared_page = w.blob("shared-page", old).await;
    let shared_pdf = w.blob("shared.pdf", old).await;
    let shared_render = w.render("shared", &shared_pdf, &[&shared_page], old).await;
    let feature = w.build(3, "old-feature", 200).await;
    let s_feature = w.snapshot(feature, "contract", &feature_head, Some(&contract), None, Some(&overlay)).await;
    w.snapshot(feature, "terms", &shared_page, None, Some(shared_render), None).await;
    let recent = w.build(4, "new-feature", 2).await;
    w.snapshot(recent, "terms", &shared_page, None, Some(shared_render), None).await;

    // An image someone saved as a variant, and an upload no build has claimed yet.
    let variant = w.blob("variant", old).await;
    w.sql(
        "INSERT INTO variants (project_id, name, image) VALUES ($1, 'contract', $2) RETURNING 0::BIGINT",
        vec![w.project.into(), variant.clone().into()],
    )
    .await;
    let fresh = w.blob("fresh", 0).await;

    let dry = retention::prune(&w.db, None, 90, true).await.unwrap();
    assert!(dry.blobs >= 3, "{dry:?}");
    assert!(w.exists(&invoice_old).await, "a dry run deletes nothing");

    // The store delete is checked when there's a store; the rows are checked either way.
    let store = BlobStore::from_context(&boot.app_context).ok();
    let store = match store {
        Some(s) if s.ensure_bucket().await.is_ok() => Some(s),
        _ => None,
    };
    let stored_overlay = match &store {
        Some(s) => {
            let sha = s.put(format!("{}-overlay-bytes", w.tag).into_bytes(), "image/png").await.unwrap();
            w.sql(
                "INSERT INTO blobs (sha256, size, content_type, created_at) VALUES ($1, 10, 'image/png', \
                 now() - interval '200 days') RETURNING 0::BIGINT",
                vec![sha.clone().into()],
            )
            .await;
            w.sql(
                "UPDATE diffs SET overlay_blob = $1 WHERE overlay_blob = $2 RETURNING 0::BIGINT",
                vec![sha.clone().into(), overlay.clone().into()],
            )
            .await;
            Some(sha)
        }
        None => None,
    };

    let report = retention::prune(&w.db, store.as_ref(), 90, false).await.unwrap();
    assert_eq!(report.store_errors, 0);

    assert!(w.exists(&contract).await, "a two-year-old current baseline stays");
    assert!(w.exists(&contract_pdf).await, "with its render's source");
    assert!(w.exists(&invoice_new).await, "the newest main build stays");
    assert!(!w.exists(&invoice_old).await, "a replaced baseline's image goes");
    assert!(!w.exists(&feature_head).await, "an old feature branch's images go");
    assert!(!w.exists(&overlay).await, "and its diff overlays");
    assert!(w.exists(&shared_page).await, "a render shared with a recent build stays");
    assert!(w.exists(&shared_pdf).await);
    assert!(w.exists(&variant).await, "variants stay");
    assert!(w.exists(&fresh).await, "a recent upload stays");

    let renders = |id: i64| w.sql("SELECT count(*) FROM renders WHERE id = $1", vec![id.into()]);
    assert_eq!(renders(contract_render).await, Some(1));
    assert_eq!(renders(shared_render).await, Some(1));
    assert_eq!(
        w.sql("SELECT count(*) FROM snapshots WHERE id = $1", vec![s_feature.into()]).await,
        Some(1),
        "snapshot rows stay"
    );
    assert_eq!(
        w.sql(
            "SELECT count(*) FROM diffs d JOIN snapshot_pages p ON p.diff_id = d.id \
             WHERE p.snapshot_id = $1 AND d.overlay_blob IS NULL",
            vec![s_feature.into()]
        )
        .await,
        Some(1),
        "the diff row stays, without its overlay"
    );
    if let (Some(store), Some(sha)) = (&store, stored_overlay) {
        assert!(!store.exists(&sha).await.unwrap(), "the object is deleted from the store");
    }

    // A second run finds nothing more of this test's.
    retention::prune(&w.db, store.as_ref(), 90, false).await.unwrap();
    assert!(w.exists(&contract).await && w.exists(&shared_page).await);
}
