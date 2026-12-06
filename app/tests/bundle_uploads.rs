//! Bundle uploads (sc-8868 part 3): many new files for a build as one tar.zst, declared first, PUT to one presigned
//! URL, then checked whole and stored by a job. A bundle is untrusted input, so each way a bad one can be made is
//! refused, stores nothing, and fails its build with the reason.
//!
//! Every test makes its own images from a fresh UUID: the bucket is shared by every test, and blobs are keyed by
//! content, so a fixed image one test deletes could be another's.

use std::collections::HashSet;

use app::models::{Build, BundleUpload};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use visualci_core::bundle;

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

/// `n` small PNGs no other test (or run) uploads.
fn fresh_pngs(n: usize) -> Vec<Vec<u8>> {
    let seed = laravel::str::uuid7();
    let seed = seed.as_bytes();
    (0..n)
        .map(|i| {
            let colour = image::Rgba([seed[15], seed[14], seed[13] ^ u8::try_from(i).unwrap(), 255]);
            let mut image = image::RgbaImage::from_pixel(16, 16, colour);
            // The seed's other bytes in the first row, so two runs' images differ even when three bytes collide
            for (x, b) in seed.iter().enumerate() {
                image.put_pixel(u32::try_from(x).unwrap(), 0, image::Rgba([*b, 0, 0, 255]));
            }
            let mut bytes = Vec::new();
            image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
            bytes
        })
        .collect()
}

fn sha(bytes: &[u8]) -> String {
    visualci_core::sha256_hex(bytes)
}

async fn create(app: &Application, token: &str) -> String {
    let created = app
        .post("/api/v1/builds")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "commit": "c1", "branch": "main", "parent_commits": ["c0"] }))
        .await;
    created.assert_ok();
    created.json()["id"].as_str().unwrap().to_string()
}

/// Register one image snapshot per file, uploading nothing.
async fn register(app: &Application, token: &str, id: &str, files: &[Vec<u8>]) {
    let params: Vec<Value> = files
        .iter()
        .enumerate()
        .map(|(i, b)| {
            json!({ "name": format!("shot-{i}"), "kind": "image", "sha256": sha(b), "size": b.len(),
                    "content_type": "image/png" })
        })
        .collect();
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "snapshots": params }))
        .await;
    registered.assert_ok();
    let urls =
        registered.json()["snapshots"].as_array().unwrap().iter().filter(|s| s["upload_url"].is_string()).count();
    assert_eq!(urls, files.len(), "every file is new");
}

/// A bundle of these files, each named by its hash, as the CLI writes one.
fn bundle_of(files: &[Vec<u8>]) -> Vec<u8> {
    let mut w = bundle::Writer::new(Vec::new()).unwrap();
    for f in files {
        w.add(&sha(f), f).unwrap();
    }
    w.finish().unwrap()
}

/// A tar.zst of hand-made entries (type, name, data, the size its header claims), for what `Writer` won't make.
fn raw_bundle(entries: &[(tar::EntryType, &str, &[u8], u64)]) -> Vec<u8> {
    let mut tar = tar::Builder::new(zstd::Encoder::new(Vec::new(), 3).unwrap());
    for (kind, name, data, size) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(*size);
        header.set_entry_type(*kind);
        header.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        let body = std::io::Read::chain(*data, std::io::repeat(0)).take_size(*size);
        tar.append(&header, body).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

trait TakeSize: std::io::Read + Sized {
    fn take_size(self, n: u64) -> std::io::Take<Self> {
        std::io::Read::take(self, n)
    }
}
impl<R: std::io::Read> TakeSize for R {}

/// Declare a bundle of these files (hash and size) with this compressed size.
async fn declare(app: &Application, token: &str, id: &str, files: &[(String, u64)], compressed: u64) -> TestResponse {
    let files: Vec<Value> = files.iter().map(|(s, n)| json!({ "sha256": s, "size": n })).collect();
    app.post(format!("/api/v1/builds/{id}/bundles"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "files": files, "compressed_size": compressed }))
        .await
}

fn declared(files: &[Vec<u8>]) -> Vec<(String, u64)> {
    files.iter().map(|f| (sha(f), f.len() as u64)).collect()
}

async fn put(url: &str, bytes: Vec<u8>) -> reqwest::StatusCode {
    reqwest::Client::new()
        .put(url)
        .header("content-type", "application/zstd")
        .body(bytes)
        .send()
        .await
        .unwrap()
        .status()
}

async fn complete(app: &Application, token: &str, id: &str, bundle: &str) -> TestResponse {
    app.post(format!("/api/v1/builds/{id}/bundles/{bundle}/complete"))
        .header("authorization", format!("Bearer {token}"))
        .await
}

async fn finalize(app: &Application, token: &str, id: &str) -> Value {
    let done =
        app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", format!("Bearer {token}")).await;
    done.assert_ok();
    done.json().clone()
}

/// Declare, upload and complete a bundle; returns the bundle's id.
async fn send(app: &Application, token: &str, id: &str, files: &[(String, u64)], bytes: Vec<u8>) -> String {
    let answer = declare(app, token, id, files, bytes.len() as u64).await;
    answer.assert_ok();
    let bundle = answer.json()["id"].as_str().unwrap().to_string();
    let status = put(answer.json()["upload_url"].as_str().unwrap(), bytes).await;
    assert!(status.is_success(), "uploading the bundle: {status}");
    complete(app, token, id, &bundle).await.assert_ok();
    bundle
}

async fn bundle_row(pid: &str) -> laravel::Result<BundleUpload> {
    let pid: laravel::str::Uuid = pid.parse().unwrap();
    Ok(BundleUpload::query().filter(BundleUpload::pid.eq(pid)).first().await?.expect("the bundle"))
}

/// A bad bundle: its build fails with an error naming why, nothing of it is stored, and its object is gone.
async fn assert_refused(
    app: &Application,
    token: &str,
    id: &str,
    bundle: &str,
    files: &[Vec<u8>],
    why: &str,
) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let row = bundle_row(bundle).await?;
    assert_eq!(row.state, "failed", "{:?}", row.error);
    assert!(row.error.as_deref().unwrap_or_default().contains(why), "{:?} should say {why:?}", row.error);
    let done = finalize(app, token, id).await;
    assert_eq!(done["state"], "failed", "{done}");
    let error = done["error"].as_str().unwrap_or_default();
    assert!(error.contains("A bundle of") && error.contains(why), "{error}");
    for f in files {
        assert!(!store.exists(&sha(f)).await?, "nothing of a refused bundle is stored");
    }
    assert_eq!(store.object_size(&row.object_key).await?, None, "the bundle's object is deleted");
    Ok(())
}

#[laravel::test]
async fn a_bundle_stores_every_file_and_the_build_compares_them(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(3);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let bundle = send(&app, &token, &id, &declared(&files), bundle_of(&files)).await;
    let row = bundle_row(&bundle).await?;
    assert_eq!(row.state, "done", "{:?}", row.error);
    for f in &files {
        assert_eq!(store.verify(&sha(f)).await?, Some(f.len() as u64), "stored under its hash");
    }
    assert_eq!(store.object_size(&row.object_key).await?, None, "the bundle's object is deleted once unpacked");
    let done = finalize(&app, &token, &id).await;
    assert_eq!((done["state"].as_str(), done["stats"]["added"].as_i64()), (Some("completed"), Some(3)), "{done}");
    Ok(())
}

#[laravel::test]
async fn a_build_waits_for_a_bundle_still_unpacking(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(2);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let bytes = bundle_of(&files);
    let answer = declare(&app, &token, &id, &declared(&files), bytes.len() as u64).await;
    answer.assert_ok();
    let bundle = answer.json()["id"].as_str().unwrap().to_string();
    assert!(put(answer.json()["upload_url"].as_str().unwrap(), bytes).await.is_success());
    // Uploaded, with its job not run yet (as on a real queue).
    let pid: laravel::str::Uuid = bundle.parse().unwrap();
    db::query!("UPDATE bundle_uploads SET state = 'uploaded' WHERE pid = {pid}").update().await?;
    let waiting = finalize(&app, &token, &id).await;
    assert_eq!(waiting["state"], "processing", "the files aren't stored yet: {waiting}");
    app::domain::bundles::unpack(bundle_row(&bundle).await?, &fixtures::blob_store().await?).await?;
    let build = Build::query().filter(Build::pid.eq(id.parse::<laravel::str::Uuid>().unwrap())).first().await?.unwrap();
    assert_eq!(build.state, "completed", "the unpacking ran the build again: {:?}", build.error);
    Ok(())
}

#[laravel::test]
async fn a_file_whose_bytes_dont_match_its_name_fails_the_build_and_stores_nothing(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(3);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    // The last file's name with other bytes of the same length: the first two are good, and still nothing is stored.
    let mut forged = files[2].clone();
    let last = forged.len() - 20;
    forged[last] ^= 0xff;
    let mut w = bundle::Writer::new(Vec::new()).unwrap();
    w.add(&sha(&files[0]), &files[0]).unwrap();
    w.add(&sha(&files[1]), &files[1]).unwrap();
    w.add(&sha(&files[2]), &forged).unwrap();
    let bundle = send(&app, &token, &id, &declared(&files), w.finish().unwrap()).await;
    assert_refused(&app, &token, &id, &bundle, &files, "SHA-256").await
}

#[laravel::test]
async fn a_file_it_didnt_declare_fails_the_build(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(3);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files[..2]).await;
    // Declares two, holds a third in place of the second.
    let bytes = bundle_of(&[files[0].clone(), files[2].clone()]);
    let mut decl = declared(&files[..2]);
    decl[1].1 = files[2].len() as u64;
    let bundle = send(&app, &token, &id, &decl, bytes).await;
    assert_refused(&app, &token, &id, &bundle, &files, "didn't declare").await
}

#[laravel::test]
async fn a_declared_file_missing_from_the_bundle_fails_the_build(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(3);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let bundle = send(&app, &token, &id, &declared(&files), bundle_of(&files[..2])).await;
    assert_refused(&app, &token, &id, &bundle, &files, "missing 1 of the 3").await
}

#[laravel::test]
async fn links_and_paths_outside_fail_the_build(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    for (kind, prefix, why) in [
        (tar::EntryType::Symlink, "", "isn't a regular file"),
        (tar::EntryType::Directory, "", "isn't a regular file"),
        (tar::EntryType::Regular, "../", "must be relative"),
        (tar::EntryType::Regular, "/", "must be relative"),
    ] {
        let files = fresh_pngs(1);
        let id = create(&app, &token).await;
        register(&app, &token, &id, &files).await;
        let name = format!("{prefix}{}", sha(&files[0]));
        let data: &[u8] = if kind == tar::EntryType::Regular { &files[0] } else { b"" };
        let bytes = raw_bundle(&[(kind, &name, data, data.len() as u64)]);
        let bundle = send(&app, &token, &id, &declared(&files), bytes).await;
        assert_refused(&app, &token, &id, &bundle, &files, why).await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_zstd_bomb_stops_at_the_declared_size(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(1);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    // The declared file's name, with a header claiming 48 MiB (under a file's limit), nearly all zeros: a few KiB
    // compressed, refused from the header before any of it is unpacked.
    let bytes = raw_bundle(&[(tar::EntryType::Regular, &sha(&files[0]), &files[0], 48 << 20)]);
    assert!(bytes.len() < 64 << 10, "{} bytes", bytes.len());
    let bundle = send(&app, &token, &id, &declared(&files), bytes).await;
    assert_refused(&app, &token, &id, &bundle, &files, "unpacks to more than").await
}

#[laravel::test]
async fn more_entries_than_declared_fail_the_build(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(2);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    // The smaller file twice, then the other: three entries for two declared. The bundle may unpack to no more than
    // the declared total, checked before each entry, so duplicating the larger file would trip that limit first.
    let (small, large) = if files[0].len() <= files[1].len() { (&files[0], &files[1]) } else { (&files[1], &files[0]) };
    let mut w = bundle::Writer::new(Vec::new()).unwrap();
    for f in [small, small, large] {
        w.add(&sha(f), f).unwrap();
    }
    let bundle = send(&app, &token, &id, &declared(&files), w.finish().unwrap()).await;
    assert_refused(&app, &token, &id, &bundle, &files, "twice").await
}

#[laravel::test]
async fn a_declaration_is_checked_against_the_limits_and_the_builds_own_files(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(2);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files[..1]).await;
    let one = declared(&files[..1]);
    type Case = (Vec<(String, u64)>, u64, &'static str);
    let cases: Vec<Case> = vec![
        (vec![], 100, "at least one file"),
        (declared(&files), 1000, "isn't the file of any snapshot registered in this build"),
        (vec![one[0].clone(), one[0].clone()], 1000, "declared twice"),
        (vec![("not-a-hash".into(), 10)], 100, "isn't a SHA-256"),
        (vec![(one[0].0.clone(), 65 << 20)], 100, "more than the"),
        (one.clone(), 0, "isn't possible"),
        (one.clone(), app::domain::bundles::max_compressed(1, one[0].1) + 1, "isn't possible"),
        ((0..=app::domain::bundles::MAX_FILES).map(|i| (format!("{i:064x}"), 1)).collect(), 100, "at most 1000 files"),
    ];
    for (files, compressed, why) in cases {
        let answer = declare(&app, &token, &id, &files, compressed).await;
        answer.assert_status(400);
        let text = answer.json()["description"].as_str().unwrap_or_default().to_string();
        assert!(text.contains(why), "{text:?} should say {why:?}");
    }
    assert_eq!(BundleUpload::query().count().await?, 0, "nothing refused is recorded");
    Ok(())
}

#[laravel::test]
async fn a_bundle_is_completed_once_and_only_once_uploaded(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(2);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let bytes = bundle_of(&files);
    let answer = declare(&app, &token, &id, &declared(&files), bytes.len() as u64).await;
    answer.assert_ok();
    let (bundle, url) =
        (answer.json()["id"].as_str().unwrap().to_string(), answer.json()["upload_url"].as_str().unwrap().to_string());
    let early = complete(&app, &token, &id, &bundle).await;
    early.assert_status(400);
    assert!(early.json()["description"].as_str().unwrap().contains("nothing was uploaded"), "{}", early.json());
    // The URL takes exactly the declared size: a byte more is refused by the store.
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(!put(&url, longer).await.is_success(), "a larger upload than declared is refused");
    assert!(put(&url, bytes).await.is_success());
    let first = complete(&app, &token, &id, &bundle).await;
    first.assert_ok();
    // A client retrying a complete whose answer it lost gets the bundle's state, and nothing runs twice.
    let again = complete(&app, &token, &id, &bundle).await;
    again.assert_ok();
    assert_eq!(again.json()["state"], "done", "{}", again.json());
    // Another project's token can't complete it.
    let other = project_token().await?;
    complete(&app, &other, &id, &bundle).await.assert_status(404);
    Ok(())
}

#[laravel::test]
async fn an_expired_bundle_cant_be_completed(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(1);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let answer = declare(&app, &token, &id, &declared(&files), 100).await;
    answer.assert_ok();
    let bundle = answer.json()["id"].as_str().unwrap().to_string();
    let pid: laravel::str::Uuid = bundle.parse().unwrap();
    db::query!("UPDATE bundle_uploads SET state = 'expired', object_key = '' WHERE pid = {pid}").update().await?;
    let late = complete(&app, &token, &id, &bundle).await;
    late.assert_status(409);
    assert!(late.json()["description"].as_str().unwrap().contains("expired"), "{}", late.json());
    Ok(())
}

#[laravel::test]
async fn a_file_is_in_one_open_bundle_at_a_time_and_a_repeated_declaration_returns_the_same_bundle(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(30);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    // Many open bundles at once, as a sharded run sends them: each file in one.
    let mut ids = HashSet::new();
    for f in &files[..25] {
        let answer = declare(&app, &token, &id, &declared(std::slice::from_ref(f)), 100).await;
        answer.assert_ok();
        ids.insert(answer.json()["id"].as_str().unwrap().to_string());
    }
    assert_eq!(ids.len(), 25);
    // The same declaration again is a retry: the same bundle, with a URL.
    let again = declare(&app, &token, &id, &declared(&files[..1]), 100).await;
    again.assert_ok();
    assert!(ids.contains(again.json()["id"].as_str().unwrap()), "{}", again.json());
    assert!(again.json()["upload_url"].is_string());
    assert_eq!(BundleUpload::query().count().await?, 25, "no new bundle for a retry");
    // A different declaration naming a file an open bundle holds is refused.
    let overlap = declare(&app, &token, &id, &declared(&files[..2]), 100).await;
    overlap.assert_status(409);
    let text = overlap.json()["description"].as_str().unwrap_or_default().to_string();
    assert!(
        (text.contains(&sha(&files[0])) || text.contains(&sha(&files[1]))) && text.contains("one bundle at a time"),
        "{text}"
    );
    let resized = declare(&app, &token, &id, &declared(&files[..1]), 101).await;
    resized.assert_status(409);
    // Files no open bundle holds are fine.
    declare(&app, &token, &id, &declared(&files[25..]), 100).await.assert_ok();
    Ok(())
}

/// A store at an address nothing listens on: every request to it fails at once.
fn dead_store() -> app::storage::BlobStore {
    app::storage::BlobStore::new(&app::config::Storage {
        endpoint: "http://127.0.0.1:1".into(),
        public_endpoint: None,
        bucket: "visualci".into(),
        region: "auto".into(),
        access_key_id: "none".into(),
        secret_access_key: "none".into(),
    })
    .unwrap()
}

/// Declare and upload a bundle and mark it uploaded without queueing its job (which a test's sync queue would run).
async fn uploaded(app: &Application, token: &str, id: &str, files: &[Vec<u8>]) -> laravel::Result<BundleUpload> {
    let bytes = bundle_of(files);
    let answer = declare(app, token, id, &declared(files), bytes.len() as u64).await;
    answer.assert_ok();
    assert!(put(answer.json()["upload_url"].as_str().unwrap(), bytes).await.is_success());
    let row = bundle_row(answer.json()["id"].as_str().unwrap()).await?;
    let bundle_id = row.id;
    db::query!("UPDATE bundle_uploads SET state = 'uploaded' WHERE id = {bundle_id}").update().await?;
    Ok(BundleUpload::find(bundle_id).await?.unwrap())
}

#[laravel::test]
async fn a_store_that_fails_is_tried_again_and_the_sweep_finishes_the_bundle(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(2);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let bundle = uploaded(&app, &token, &id, &files).await?;
    app::domain::bundles::unpack(bundle.clone(), &dead_store()).await?;
    let row = BundleUpload::find(bundle.id).await?.unwrap();
    assert_eq!((row.state.as_str(), row.attempts), ("uploaded", 1), "{:?}", row.error);
    assert!(store.object_size(&row.object_key).await?.is_some(), "the object stays for the next attempt");
    let waiting = finalize(&app, &token, &id).await;
    assert_eq!(waiting["state"], "processing", "the build waits: {waiting}");
    // The sweep dispatches it again once it's been left a while, and this time the store works.
    let bundle_id = bundle.id;
    db::query!("UPDATE bundle_uploads SET updated_at = now() - interval '11 minutes' WHERE id = {bundle_id}")
        .update()
        .await?;
    let swept = app::domain::bundles::sweep(Some(&store)).await?;
    assert_eq!(swept.redispatched, 1, "{swept:?}");
    assert_eq!(BundleUpload::find(bundle_id).await?.unwrap().state, "done");
    for f in &files {
        assert!(store.exists(&sha(f)).await?, "stored on the second attempt");
    }
    Ok(())
}

#[laravel::test]
async fn a_store_that_keeps_failing_fails_the_bundle_after_three_attempts(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(2);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let bundle = uploaded(&app, &token, &id, &files).await?;
    for attempt in 1..=app::domain::bundles::MAX_ATTEMPTS {
        let row = BundleUpload::find(bundle.id).await?.unwrap();
        assert_eq!(row.state, "uploaded", "attempt {attempt}");
        app::domain::bundles::unpack(row, &dead_store()).await?;
    }
    let row = BundleUpload::find(bundle.id).await?.unwrap();
    assert_eq!(row.state, "failed");
    assert!(row.error.as_deref().unwrap_or_default().contains("the store kept failing"), "{:?}", row.error);
    let done = finalize(&app, &token, &id).await;
    assert_eq!(done["state"], "failed", "{done}");
    assert!(done["error"].as_str().unwrap_or_default().contains("the store kept failing"), "{done}");
    for f in &files {
        assert!(!store.exists(&sha(f)).await?);
    }
    // The dead store couldn't delete the object either: the sweep does, an hour on.
    assert!(store.object_size(&row.object_key).await?.is_some());
    let bundle_id = bundle.id;
    db::query!("UPDATE bundle_uploads SET updated_at = now() - interval '2 hours' WHERE id = {bundle_id}")
        .update()
        .await?;
    app::domain::bundles::sweep(Some(&store)).await?;
    assert_eq!(store.object_size(&row.object_key).await?, None);
    Ok(())
}

#[laravel::test]
async fn the_sweep_fails_a_stopped_unpacking_and_clears_old_bundles(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(2);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let bytes = bundle_of(&files);
    let answer = declare(&app, &token, &id, &declared(&files[..1]), bytes.len() as u64).await;
    answer.assert_ok();
    let stuck = answer.json()["id"].as_str().unwrap().to_string();
    assert!(put(answer.json()["upload_url"].as_str().unwrap(), bytes).await.is_success());
    let never = declare(&app, &token, &id, &declared(&files[1..]), 100).await;
    never.assert_ok();
    let never = never.json()["id"].as_str().unwrap().to_string();
    // One left unpacking by a worker that died on its last attempt, one declared and never completed, both long ago.
    let (stuck_pid, never_pid): (laravel::str::Uuid, laravel::str::Uuid) =
        (stuck.parse().unwrap(), never.parse().unwrap());
    db::query!(
        "UPDATE bundle_uploads SET state = 'unpacking', attempts = 2, updated_at = now() - interval '2 hours' \
         WHERE pid = {stuck_pid}"
    )
    .update()
    .await?;
    db::query!("UPDATE bundle_uploads SET updated_at = now() - interval '2 hours' WHERE pid = {never_pid}")
        .update()
        .await?;
    let waiting = finalize(&app, &token, &id).await;
    assert_eq!(waiting["state"], "processing", "{waiting}");
    let swept = app::domain::bundles::sweep(Some(&store)).await?;
    assert_eq!(
        (swept.stopped, swept.expired),
        (1, 1),
        "the stopped one fails; the never-completed one expires: {swept:?}"
    );
    assert_eq!(bundle_row(&never).await?.state, "expired");
    let row = bundle_row(&stuck).await?;
    assert_eq!((row.state.as_str(), row.error.as_deref()), ("failed", Some(app::domain::bundles::STOPPED)));
    let build = Build::query().filter(Build::pid.eq(id.parse::<laravel::str::Uuid>().unwrap())).first().await?.unwrap();
    assert_eq!(build.state, "failed", "the build fails with its bundle");
    assert!(build.error.as_deref().unwrap_or_default().contains(app::domain::bundles::STOPPED), "{:?}", build.error);
    // The next sweep, an hour on, deletes the failed one's object (the job that stopped never did).
    assert!(store.object_size(&row.object_key).await?.is_some(), "still there after the stopped job");
    db::query!("UPDATE bundle_uploads SET updated_at = now() - interval '2 hours'").update().await?;
    let swept = app::domain::bundles::sweep(Some(&store)).await?;
    assert_eq!(swept.expired, 1, "{swept:?}");
    assert_eq!(store.object_size(&row.object_key).await?, None);
    assert_eq!(app::domain::bundles::sweep(Some(&store)).await?.expired, 0, "nothing is swept twice");
    Ok(())
}

#[laravel::test]
async fn a_worker_killed_mid_unpack_is_an_attempt_and_the_sweep_tries_again(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(2);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let bundle = uploaded(&app, &token, &id, &files).await?;
    let bundle_id = bundle.id;
    db::query!(
        "UPDATE bundle_uploads SET state = 'unpacking', updated_at = now() - interval '30 minutes' WHERE id = {bundle_id}"
    )
    .update()
    .await?;
    let swept = app::domain::bundles::sweep(Some(&store)).await?;
    assert_eq!((swept.stopped, swept.redispatched), (0, 1), "{swept:?}");
    let row = BundleUpload::find(bundle_id).await?.unwrap();
    assert_eq!((row.state.as_str(), row.attempts, row.error.as_deref()), ("done", 1, None));
    for f in &files {
        assert!(store.exists(&sha(f)).await?);
    }
    Ok(())
}

#[laravel::test]
async fn declaring_again_in_any_order_keeps_the_bundle_from_expiring(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let files = fresh_pngs(3);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    // Another pending bundle of the same compressed size comes first, so a retry has to look past it.
    declare(&app, &token, &id, &declared(&files[2..]), 100).await.assert_ok();
    let first = declare(&app, &token, &id, &declared(&files[..2]), 100).await;
    first.assert_ok();
    let bundle = first.json()["id"].as_str().unwrap().to_string();
    let pid: laravel::str::Uuid = bundle.parse().unwrap();
    db::query!("UPDATE bundle_uploads SET updated_at = now() - interval '59 minutes' WHERE pid = {pid}")
        .update()
        .await?;
    let mut reversed = declared(&files[..2]);
    reversed.reverse();
    let again = declare(&app, &token, &id, &reversed, 100).await;
    again.assert_ok();
    assert_eq!(again.json()["id"].as_str().unwrap(), bundle, "{}", again.json());
    db::query!("UPDATE bundle_uploads SET updated_at = updated_at - interval '2 minutes' WHERE pid = {pid}")
        .update()
        .await?;
    app::domain::bundles::sweep(Some(&store)).await?;
    assert_eq!(bundle_row(&bundle).await?.state, "pending", "the retry started its hour again");
    Ok(())
}

/// `/status` says how long the oldest unpack job has waited on the `bundles` queue with no worker taking it
/// (worker-bundles' alert): the bundles sweep's redispatch doesn't reset it, and a job whose worker died counts from
/// when its lease lapsed.
#[laravel::test]
async fn status_reports_the_oldest_unpack_waiting_for_a_worker(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let waiting = async || app.get("/status").await.json()["oldest_bundle_unpack_seconds"].as_i64().unwrap();
    assert_eq!(waiting().await, 0, "nothing queued");
    // A bundle uploaded 11 minutes ago whose job no worker took.
    let files = fresh_pngs(1);
    let id = create(&app, &token).await;
    register(&app, &token, &id, &files).await;
    let bundle_id = uploaded(&app, &token, &id, &files).await?.id;
    db::query!("UPDATE bundle_uploads SET updated_at = now() - interval '11 minutes' WHERE id = {bundle_id}")
        .update()
        .await?;
    db::query!(
        "INSERT INTO jobs (queue, payload, attempts, available_at, created_at) \
         VALUES ('bundles', '{{}}', 0, now() - interval '11 minutes', now() - interval '11 minutes')"
    )
    .insert()
    .await?;
    assert!((660..760).contains(&waiting().await), "eleven minutes unclaimed");
    // The sweep sends it again (in tests the sync queue runs that job), which leaves the waiting one as old as it was.
    let swept = app::domain::bundles::sweep(Some(&store)).await?;
    assert_eq!(swept.redispatched, 1, "{swept:?}");
    assert!(waiting().await >= 660, "the sweep doesn't hide it");
    // A worker takes it, then dies: the job counts again once its lease has lapsed.
    db::query!("UPDATE jobs SET reserved_at = now() WHERE queue = 'bundles'").update().await?;
    assert_eq!(waiting().await, 0, "a worker took it");
    db::query!("UPDATE jobs SET reserved_at = now() - interval '12 minutes' WHERE queue = 'bundles'").update().await?;
    assert!((660..760).contains(&waiting().await), "its lease lapsed 11 minutes ago");
    db::query!("DELETE FROM jobs WHERE queue = 'bundles'").delete().await?;
    Ok(())
}
