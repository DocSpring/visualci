//! Processing builds end to end through the CI API, against the blob store (RustFS in CI): baselines, comparisons,
//! page rows only for changes, and unchanged groups read from the build that holds them (docs/design-storage.md).

use app::models::{Build, Snapshot, SnapshotPage};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn project_token() -> laravel::Result<String> {
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "web").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok(token)
}

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

/// Send one build of these screenshots on commit `commit` (its parent `parent`), uploading new files, and finalize it.
async fn run(app: &Application, token: &str, commit: &str, parent: &str, shots: &[(&str, [u8; 3])]) -> Value {
    let id = send(app, token, commit, parent, shots).await;
    finalize(app, token, &id).await
}

async fn finalize(app: &Application, token: &str, id: &str) -> Value {
    let done =
        app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", format!("Bearer {token}")).await;
    done.assert_ok();
    done.json().clone()
}

/// Create a build and send these screenshots (uploading new files), without finalizing it. Returns its id.
async fn send(app: &Application, token: &str, commit: &str, parent: &str, shots: &[(&str, [u8; 3])]) -> String {
    let auth = format!("Bearer {token}");
    let build = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": commit, "branch": "main", "parent_commits": [parent] }))
        .await;
    build.assert_ok();
    let id = build.json()["id"].as_str().unwrap().to_string();
    let mut files = Vec::new();
    let mut snapshots = Vec::new();
    for (name, rgb) in shots {
        let bytes = png(*rgb);
        let sha = visualci_core::sha256_hex(&bytes);
        let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
        snapshots.push(json!({
            "name": name, "kind": "image", "fingerprint": visualci_core::image_hash::fingerprint_rgba(&image),
            "sha256": sha, "size": bytes.len(), "content_type": "image/png"
        }));
        files.push(bytes);
    }
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": snapshots }))
        .await;
    registered.assert_ok();
    let client = reqwest::Client::new();
    for (answer, bytes) in registered.json()["snapshots"].as_array().unwrap().iter().zip(files) {
        if let Some(url) = answer["upload_url"].as_str() {
            let put = client.put(url).header("content-type", "image/png").body(bytes).send().await.expect("an upload");
            assert!(put.status().is_success(), "uploading: {}", put.status());
        }
    }
    id
}

async fn states(number: i32) -> laravel::Result<Vec<(String, String, bool)>> {
    let build = Build::query().filter(Build::number.eq(number)).first().await?.expect("the build");
    let all = app::domain::snapshots::of_build(build.id).await?;
    for s in &all {
        if let Some(e) = &s.error {
            eprintln!("{}: {e}", s.name);
        }
    }
    Ok(all.into_iter().map(|s| (s.name, s.state, s.sourced)).collect())
}

#[laravel::test]
async fn builds_compare_with_their_baselines_and_read_unchanged_groups_from_the_build_that_holds_them(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (red, green) = ([255, 0, 0], [0, 200, 0]);

    // #1: the first build adds both screenshots and is approved on its own.
    let first = run(&app, &token, "c1", "c0", &[("home/hero/desktop.png", red), ("about/team/desktop.png", red)]).await;
    let errors: Vec<(String, Option<String>)> =
        Snapshot::query().get().await?.into_iter().map(|s| (s.name, s.error)).collect();
    assert_eq!(
        (first["state"].as_str(), first["review_state"].as_str()),
        (Some("completed"), Some("auto_approved")),
        "{first} {errors:?}"
    );
    assert_eq!(
        states(1).await?,
        vec![
            ("about/team/desktop.png".into(), "added".into(), false),
            ("home/hero/desktop.png".into(), "added".into(), false)
        ]
    );

    // #2: nothing changed. Its groups are read from #1: it holds no snapshot rows of its own, and no page rows.
    let second =
        run(&app, &token, "c2", "c1", &[("home/hero/desktop.png", red), ("about/team/desktop.png", red)]).await;
    assert_eq!(second["conclusion"], "unchanged");
    assert_eq!(second["stats"]["unchanged"], 2);
    assert_eq!(
        states(2).await?,
        vec![
            ("about/team/desktop.png".into(), "unchanged".into(), true),
            ("home/hero/desktop.png".into(), "unchanged".into(), true)
        ]
    );
    let two = Build::query().filter(Build::number.eq(2)).first().await?.unwrap();
    assert_eq!(Snapshot::query().filter(Snapshot::build_id.eq(two.id)).count().await?, 0, "no rows of its own");

    // #3: the hero changed. Its group holds its own row (changed, with page rows and a diff); the other group is read
    // from #1, which still holds it.
    let third =
        run(&app, &token, "c3", "c2", &[("home/hero/desktop.png", green), ("about/team/desktop.png", red)]).await;
    assert_eq!(third["conclusion"], "changes");
    assert_eq!(third["review_state"], "pending");
    assert_eq!(
        states(3).await?,
        vec![
            ("about/team/desktop.png".into(), "unchanged".into(), true),
            ("home/hero/desktop.png".into(), "changed".into(), false)
        ]
    );
    let hero = Snapshot::query()
        .filter(Snapshot::name.eq("home/hero/desktop.png") & Snapshot::state.eq("changed"))
        .first()
        .await?
        .unwrap();
    let pages = SnapshotPage::query().filter(SnapshotPage::snapshot_id.eq(hero.id)).get().await?;
    assert_eq!(pages.len(), 1);
    assert_eq!((pages[0].state.as_str(), pages[0].diff_id.is_some()), ("changed", true));
    Ok(())
}

async fn charges(number: i32) -> laravel::Result<Vec<i64>> {
    let build = Build::query().filter(Build::number.eq(number)).first().await?.expect("the build");
    let id = build.id;
    let rows = db::query!("SELECT amount FROM credit_transactions WHERE build_id = {id} ORDER BY id").select().await?;
    Ok(rows.iter().map(|r| r.try_get::<i64>("amount").unwrap()).collect())
}

#[laravel::test]
async fn finalizing_twice_processes_and_charges_once(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let id = send(&app, &token, "c1", "c0", &[("home/hero/desktop.png", [255, 0, 0])]).await;
    let first = finalize(&app, &token, &id).await;
    let again = finalize(&app, &token, &id).await;
    assert_eq!((first["state"].as_str(), again["state"].as_str()), (Some("completed"), Some("completed")));
    assert_eq!(charges(1).await?, vec![-1], "one snapshot check, charged once");
    Ok(())
}

#[laravel::test]
async fn shards_finalizing_at_once_process_the_build_once(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let id = send(&app, &token, "c1", "c0", &[("home/hero/desktop.png", [255, 0, 0])]).await;
    let (a, b) = tokio::join!(finalize(&app, &token, &id), finalize(&app, &token, &id));
    assert_eq!((a["state"].as_str(), b["state"].as_str()), (Some("completed"), Some("completed")));
    assert_eq!(charges(1).await?, vec![-1]);
    assert_eq!(states(1).await?, vec![("home/hero/desktop.png".into(), "added".into(), false)]);
    Ok(())
}

#[laravel::test]
async fn an_organization_out_of_credits_gets_a_failed_build_that_says_why(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let org: i64 = db::query!("SELECT organization_id FROM projects LIMIT 1").scalar().await?.unwrap();
    db::query!(
        "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind) VALUES ({org}, -25000, 0, 'build')"
    )
    .insert()
    .await?;
    let id = send(&app, &token, "c1", "c0", &[("home/hero/desktop.png", [255, 0, 0])]).await;
    let done = finalize(&app, &token, &id).await;
    assert_eq!(done["state"], "failed");
    let error = done["error"].as_str().unwrap();
    assert!(error.contains("has used this month's 25,000 credits on the Free plan"), "{error}");
    Ok(())
}

#[laravel::test]
async fn a_build_whose_manifest_matches_writes_no_snapshots_and_is_charged_one_group_check(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    run(&app, &token, "c1", "c0", &[("home/hero/desktop.png", [255, 0, 0]), ("about/team/desktop.png", [0, 0, 255])])
        .await;
    // The client hashes the same entries the server does.
    let one = Build::query().filter(Build::number.eq(1)).first().await?.unwrap();
    let entries: Vec<visualci_core::manifest::Entry> =
        app::domain::snapshots::of_build(one.id).await?.iter().map(app::domain::groups::entry_of).collect();
    let grouping = app::domain::groups::grouping(None);
    let groups: Vec<Value> = visualci_core::manifest::groups(&entries, grouping)
        .into_iter()
        .map(|g| json!({ "key": g.key, "hash": g.hash, "count": g.count }))
        .collect();
    let auth = format!("Bearer {token}");
    let build = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": "c2", "branch": "main", "parent_commits": ["c1"] }))
        .await
        .json()
        .clone();
    let id = build["id"].as_str().unwrap().to_string();
    let checked = app
        .post(format!("/api/v1/builds/{id}/groups"))
        .header("authorization", &auth)
        .json(json!({ "manifest_hash": visualci_core::manifest::manifest_hash(&entries), "groups": groups }))
        .await;
    checked.assert_ok();
    assert_eq!(checked.json()["same_as_build"], 1);
    let done = finalize(&app, &token, &id).await;
    assert_eq!((done["state"].as_str(), done["conclusion"].as_str()), (Some("completed"), Some("unchanged")));
    let two = Build::query().filter(Build::number.eq(2)).first().await?.unwrap();
    assert_eq!(Snapshot::query().filter(Snapshot::build_id.eq(two.id)).count().await?, 0, "no rows written");
    assert_eq!(states(2).await?.len(), 2);
    assert_eq!(charges(2).await?, vec![-1], "one credit: the manifest's group check");
    Ok(())
}

/// Production, 3 Dec 2026: a build's processing held one transaction for the whole run, storage requests and diffs
/// included, and the blob rows it wrote stayed locked: an upload registering one of those blobs waited 30 seconds and
/// failed. While processing waits on the store (here a store that never answers), an upload registering one of its
/// blobs goes ahead.
#[laravel::test]
async fn an_upload_registering_a_blob_does_not_wait_for_a_build_processing_it(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let auth = format!("Bearer {token}");
    let created = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": "c1", "branch": "main", "parent_commits": ["c0"] }))
        .await;
    created.assert_ok();
    let pid = created.json()["id"].as_str().unwrap().to_string();
    // A screenshot registered and never uploaded: processing asks the store whether it arrived.
    let bytes = png([255, 0, 0]);
    let (sha, size) = (visualci_core::sha256_hex(&bytes), i64::try_from(bytes.len()).unwrap());
    let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
    app.post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "home/hero/desktop.png", "kind": "image",
            "fingerprint": visualci_core::image_hash::fingerprint_rgba(&image),
            "sha256": sha, "size": size, "content_type": "image/png"
        }] }))
        .await
        .assert_ok();
    db::query!("UPDATE builds SET state = 'processing' WHERE pid::text = {pid}").update().await?;
    let build = Build::query().filter(Build::number.eq(1)).first().await?.expect("the build");

    // A store that accepts connections and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
    let stalled = app::storage::BlobStore::new(&app::config::Storage {
        endpoint: format!("http://{}", silent.local_addr().expect("its address")),
        public_endpoint: None,
        bucket: "visualci".into(),
        region: "auto".into(),
        access_key_id: "visualci".into(),
        secret_access_key: "visualci-dev-secret".into(),
    })?;

    let mut processing = Box::pin(app::domain::processing::run(build.id, &stalled, "test"));
    let upload = async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        tokio::time::timeout(std::time::Duration::from_secs(2), app::domain::blobs::register(&sha, size, "image/png"))
            .await
    };
    let registered = tokio::select! {
        ran = &mut processing => panic!("processing finished without waiting on the store: {ran:?}"),
        registered = upload => registered,
    };
    // Stop the run that's still waiting on the store: it releases the build.
    drop(processing);
    let blob = registered.expect("registering the blob waited for processing")?;
    assert_eq!(blob.sha256, sha);
    Ok(())
}
