//! Retention and expiry: what retention keeps (the builds a kept build reads groups from, referenced texts, recent
//! texts) and deletes, and the scheduled `builds:expire` and `retention:prune` commands.

use app::domain::retention;
use app::models::{Blob, Build, Snapshot};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(8, 6, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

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

/// A finished build of one image, on its own branch.
async fn build(app: &Application, token: &str, branch: &str, rgb: [u8; 3]) -> Build {
    Box::pin(build_inner(app, token, branch, rgb)).await
}

async fn build_inner(app: &Application, token: &str, branch: &str, rgb: [u8; 3]) -> Build {
    let auth = format!("Bearer {token}");
    let created = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": &visualci_core::sha256_hex(branch.as_bytes())[..40], "branch": branch, "parent_commits": [] }))
        .await;
    created.assert_ok();
    let id = created.json()["id"].as_str().unwrap().to_string();
    let bytes = png(rgb);
    let sha = visualci_core::sha256_hex(&bytes);
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "web/home", "kind": "image", "sha256": sha, "size": bytes.len(), "content_type": "image/png",
            "fingerprint": visualci_core::image_hash::fingerprint_bytes(&bytes).unwrap(),
        }]}))
        .await;
    registered.assert_ok();
    if let Some(url) = registered.json()["snapshots"][0]["upload_url"].as_str() {
        reqwest::Client::new().put(url).header("content-type", "image/png").body(bytes).send().await.unwrap();
    }
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    assert_eq!(done.json()["state"], "completed", "{}", done.text());
    let pid: laravel::str::Uuid = id.parse().unwrap();
    Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
}

/// Make a build and its blobs older than the retention window, and nothing anyone needs: off the default branch, no
/// base, no baselines.
async fn age(build: &Build) -> laravel::Result<()> {
    let (id, project_id) = (build.id, build.project_id);
    db::query!(
        "UPDATE builds SET created_at = now() - interval '200 days', completed_at = now() - interval '200 days', \
           base_build_id = NULL WHERE id = {id}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE blobs SET created_at = now() - interval '200 days', updated_at = now() - interval '200 days' \
         WHERE sha256 IN (SELECT source_blob FROM snapshots WHERE build_id = {id})"
    )
    .update()
    .await?;
    db::query!("UPDATE snapshots SET updated_at = now() - interval '200 days' WHERE build_id = {id}").update().await?;
    db::query!("DELETE FROM baselines WHERE project_id = {project_id}").delete().await?;
    Ok(())
}

async fn blob_of(build: &Build) -> Option<Blob> {
    let snapshot = Snapshot::query().filter(Snapshot::build_id.eq(build.id)).first().await.unwrap().unwrap();
    let sha = snapshot.source_blob?;
    Blob::query().filter(Blob::sha256.eq(sha)).first().await.unwrap()
}

#[laravel::test]
async fn retention_keeps_the_builds_a_kept_build_reads_groups_from(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let holder = build(&app, &token, "old-holder", [255, 0, 0]).await;
    let forgotten = build(&app, &token, "old-forgotten", [0, 0, 255]).await;
    let reader = build(&app, &token, "recent", [0, 255, 0]).await;
    age(&holder).await?;
    age(&forgotten).await?;
    // The recent build reads a group from the old one: the old build's rows are its unchanged snapshots.
    let (reader_id, holder_id) = (reader.id, holder.id);
    let key: String =
        db::query!("SELECT group_key FROM snapshots WHERE build_id = {holder_id}").scalar().await?.unwrap();
    db::query!(
        "INSERT INTO build_groups (build_id, key, hash, snapshot_count, source_build_id) \
         VALUES ({reader_id}, {key}, 'h', 1, {holder_id})"
    )
    .insert()
    .await?;
    let read = |id: i64| async move {
        db::query!("SELECT COUNT(*) FROM effective_snapshots WHERE build_id = {id} AND sourced").scalar::<i64>().await
    };
    assert_eq!(read(reader_id).await?, Some(1), "the reader reads the holder's row");

    let counted = retention::prune(None, retention::RETENTION_DAYS, true).await?;
    assert!(blob_of(&forgotten).await.is_some(), "a dry run deletes nothing");
    assert!(counted.blobs >= 1, "{counted}");

    retention::prune(None, retention::RETENTION_DAYS, false).await?;
    assert!(blob_of(&holder).await.is_some(), "the source build's image stays");
    assert!(blob_of(&reader).await.is_some(), "the recent build's image stays");
    assert!(blob_of(&forgotten).await.is_none(), "an old build nothing reads loses its image");
    // The holder's rows stay, so the reader still reads its group, and no group resolves to no rows.
    assert_eq!(read(reader_id).await?, Some(1), "the reader still reads the holder's row");
    assert!(retention::empty_groups().await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn retention_deletes_only_unreferenced_texts_older_than_a_day(_app: Application) -> laravel::Result<()> {
    let texts = ["referenced by a render", "old and unreferenced", "new and unreferenced"]
        .map(|t| (visualci_core::sha256_hex(t.as_bytes()), t));
    for (i, (sha, body)) in texts.iter().enumerate() {
        let body: &str = body;
        let hours = if i == 2 { 1 } else { 48 };
        db::query!(
            "INSERT INTO texts (sha256, body, created_at) VALUES ({sha}, {body}, now() - make_interval(hours => {hours}))"
        )
        .insert()
        .await?;
    }
    // A render from today names the first text on its page.
    let pages = json!([{ "image": "", "fingerprint": "f", "width": 1, "height": 1, "text_sha": texts[0].0 }]);
    let source = "a".repeat(64);
    db::query!("INSERT INTO blobs (sha256, size, content_type) VALUES ({source}, 1, 'application/pdf')")
        .insert()
        .await?;
    db::query!(
        "INSERT INTO renders (source_fingerprint, renderer, source_blob, state, pages) \
         VALUES ('fp', 'pdfbox/140dpi/1', {source}, 'done', {pages})"
    )
    .insert()
    .await?;

    let report = retention::prune(None, retention::RETENTION_DAYS, false).await?;
    let left: Vec<String> = db::query!("SELECT body FROM texts ORDER BY body")
        .select()
        .await?
        .iter()
        .filter_map(|r| r.try_get::<String>("body").ok())
        .collect();
    assert_eq!(left, ["new and unreferenced", "referenced by a render"]);
    assert_eq!(report.texts, 1, "{report}");
    Ok(())
}

#[laravel::test]
async fn the_nightly_check_finds_groups_that_resolve_to_no_rows(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let holder = build(&app, &token, "holder", [1, 2, 3]).await;
    let reader = build(&app, &token, "reader", [4, 5, 6]).await;
    app.command("groups:check").await.assert_successful();

    // A group the reader reads from the holder under a key the holder has no rows for.
    let (reader_id, holder_id) = (reader.id, holder.id);
    db::query!(
        "INSERT INTO build_groups (build_id, key, hash, snapshot_count, source_build_id) \
         VALUES ({reader_id}, 'gone/', 'h', 1, {holder_id})"
    )
    .insert()
    .await?;
    assert_eq!(retention::empty_groups().await?, vec![(reader_id, "gone/".to_string())]);
    app.command("groups:check").await.assert_failed().assert_error_output_contains("1 groups resolve to no rows");
    assert_eq!(app.get("/status").await.json()["empty_groups"], 1, "and /status counts it");

    // Retention's command: a dry run counts, and fewer than 30 days is refused.
    app.command("retention:prune --dry-run").await.assert_successful().assert_output_contains("would delete");
    app.command("retention:prune --days 7").await.assert_failed();
    Ok(())
}

/// A build registering snapshots while a prune runs isn't in the prune's keep sets: what a snapshot touched in the last
/// day names stays, its file and its render alike.
#[laravel::test]
async fn retention_keeps_what_a_snapshot_registered_now_names(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let old = build(&app, &token, "old", [10, 20, 30]).await;
    age(&old).await?;
    // The same file, just registered again by a build the keep sets don't know about yet (here: the old build's own
    // row, touched now).
    let id = old.id;
    db::query!("UPDATE snapshots SET updated_at = now() WHERE build_id = {id}").update().await?;
    retention::prune(None, retention::RETENTION_DAYS, false).await?;
    let snapshot = Snapshot::query().filter(Snapshot::build_id.eq(id)).first().await?.expect("the snapshot");
    assert!(snapshot.source_blob.is_some(), "its file is still named");
    assert!(blob_of(&old).await.is_some(), "and still there");
    Ok(())
}

/// A file a new build registers while a prune has it marked for deletion keeps its row, and the build is asked to
/// upload it again: the prune deletes only rows still marked, and never what a new snapshot names.
#[laravel::test]
async fn a_blob_registered_again_while_marked_is_uploaded_again_and_kept(app: Application) -> laravel::Result<()> {
    Box::pin(registered_while_marked(app)).await
}

async fn registered_while_marked(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let old = build(&app, &token, "old", [9, 9, 9]).await;
    age(&old).await?;
    let sha = visualci_core::sha256_hex(&png([9, 9, 9]));
    // The prune's first step: marked for deletion.
    db::query!("UPDATE blobs SET deleting = true WHERE sha256 = {sha}").update().await?;

    // A new build registers the same file: the mark goes, and the build is asked to upload it again.
    let auth = format!("Bearer {token}");
    let created = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": "0123456789abcdef", "branch": "again", "parent_commits": [] }))
        .await;
    let id = created.json()["id"].as_str().unwrap().to_string();
    let bytes = png([9, 9, 9]);
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "web/home", "kind": "image", "sha256": sha, "size": bytes.len(), "content_type": "image/png",
            "fingerprint": visualci_core::image_hash::fingerprint_bytes(&bytes).unwrap(),
        }]}))
        .await;
    registered.assert_ok();
    assert!(registered.json()["snapshots"][0]["upload_url"].is_string(), "uploaded again: {}", registered.text());
    let blob = Blob::query().filter(Blob::sha256.eq(sha.clone())).first().await?.unwrap();
    assert!(!blob.deleting && blob.uploaded_at.is_none(), "the mark is gone, and the file is awaited");

    // The prune leaves it: a new snapshot names it, and it's no longer marked.
    retention::prune(Some(&store), retention::RETENTION_DAYS, false).await?;
    assert!(Blob::query().filter(Blob::sha256.eq(sha.clone())).first().await?.is_some(), "the row stays");
    assert!(store.exists(&sha).await?, "and the object");
    Ok(())
}

/// A prune works through more than one batch, each in its own transaction.
#[laravel::test]
async fn a_prune_deletes_in_batches(_app: Application) -> laravel::Result<()> {
    let n = i64::try_from(retention::BATCH).unwrap() + 5;
    db::query!(
        "INSERT INTO blobs (sha256, size, content_type, created_at, updated_at) \
         SELECT encode(sha256(i::text::bytea), 'hex'), 1, 'image/png', now() - interval '200 days', \
           now() - interval '200 days' \
         FROM generate_series(1, {n}) i"
    )
    .insert()
    .await?;
    let counted = retention::prune(None, retention::RETENTION_DAYS, true).await?;
    assert_eq!(counted.blobs, u64::try_from(n).unwrap(), "{counted}");
    let report = retention::prune(None, retention::RETENTION_DAYS, false).await?;
    assert_eq!(report.blobs, u64::try_from(n).unwrap(), "{report}");
    let left: Option<i64> = db::query!("SELECT COUNT(*) FROM blobs").scalar().await?;
    assert_eq!(left, Some(0));
    Ok(())
}

/// An old blob, unnamed by any kept build: `n` picks its hash.
async fn old_blob(n: u32) -> laravel::Result<String> {
    let sha = visualci_core::sha256_hex(format!("old blob {n}").as_bytes());
    db::query!(
        "INSERT INTO blobs (sha256, size, content_type, created_at, updated_at) \
         VALUES ({sha}, 1, 'image/png', now() - interval '200 days', now() - interval '200 days')"
    )
    .insert()
    .await?;
    Ok(sha)
}

/// A cached diff a comparison reused in the last day keeps its overlay (the build reusing it isn't in the keep sets);
/// one nobody reused loses it.
#[laravel::test]
async fn a_recently_reused_diff_keeps_its_overlay(_app: Application) -> laravel::Result<()> {
    let (used, unused) = (old_blob(1).await?, old_blob(2).await?);
    for (n, overlay, used_at) in [(1, &used, "now()"), (2, &unused, "NULL")] {
        let (base, head) = (format!("base{n}"), format!("head{n}"));
        let recent = used_at == "now()";
        db::query!(
            "INSERT INTO diffs (base_image, head_image, options_key, changed_pixels, changed_fraction, size_changed, \
               result, overlay_blob, used_at) \
             VALUES ({base}, {head}, 'k', 1, 0.1, false, '{{}}', {overlay}, CASE WHEN {recent} THEN now() END)"
        )
        .insert()
        .await?;
    }
    retention::prune(None, retention::RETENTION_DAYS, false).await?;
    let overlays: Vec<Option<String>> = db::query!("SELECT overlay_blob FROM diffs ORDER BY base_image")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get::<Option<String>>("overlay_blob").unwrap())
        .collect();
    assert_eq!(overlays, [Some(used.clone()), None]);
    assert!(Blob::query().filter(Blob::sha256.eq(used)).first().await?.is_some(), "the reused overlay stays");
    assert!(Blob::query().filter(Blob::sha256.eq(unused)).first().await?.is_none(), "the other goes");
    Ok(())
}

/// No mark outlives its run: a mark a stopped run left behind is cleared, and so is one on a blob that turns out to be
/// kept; a blob registered in the last day isn't marked at all.
#[laravel::test]
async fn no_deleting_mark_outlives_its_prune(app: Application) -> laravel::Result<()> {
    Box::pin(no_mark_outlives(app)).await
}

async fn no_mark_outlives(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    // A kept build's blob, marked by a run that stopped.
    let kept = build(&app, &token, "kept", [7, 7, 7]).await;
    let kept_sha = blob_of(&kept).await.unwrap().sha256;
    db::query!("UPDATE blobs SET deleting = true WHERE sha256 = {kept_sha}").update().await?;
    // An old blob a client registered just now (the snapshot naming it not yet committed).
    let registered = old_blob(3).await?;
    app::domain::blobs::register(&registered, 1, "image/png").await?;

    retention::prune(None, retention::RETENTION_DAYS, false).await?;
    let marked: Option<i64> = db::query!("SELECT COUNT(*) FROM blobs WHERE deleting").scalar().await?;
    assert_eq!(marked, Some(0), "no mark left");
    assert!(blob_of(&kept).await.is_some_and(|b| b.uploaded_at.is_some()), "the kept blob is still uploaded");
    assert!(Blob::query().filter(Blob::sha256.eq(registered)).first().await?.is_some(), "registered just now: kept");
    Ok(())
}

/// A release branch with no builds in the window keeps its current baselines while a pull request has ever targeted it:
/// the next pull request into it compares with them, not an older build or the default branch's. A feature branch's go.
#[laravel::test]
async fn retention_keeps_the_baselines_of_a_branch_pull_requests_target(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let release = build(&app, &token, "release-1", [255, 0, 0]).await;
    let feature = build(&app, &token, "old-feature", [0, 0, 255]).await;
    let pull = build(&app, &token, "fix-for-release", [0, 255, 0]).await;
    for b in [&release, &feature, &pull] {
        age(b).await?;
    }
    // Each branch's approved snapshot is its current baseline; the old pull request targeted release-1.
    for b in [&release, &feature] {
        let (project_id, build_id, branch, sha) = (b.project_id, b.id, b.branch.clone(), b.commit_sha.clone());
        db::query!(
            "INSERT INTO baselines (project_id, build_name, name, platform, environment, branch, commit_sha, build_id, \
               snapshot_id, approval, created_at) \
             SELECT {project_id}, 'default', name, platform, environment, {branch}, {sha}, {build_id}, id, 'approved', \
               now() - interval '200 days' FROM snapshots WHERE build_id = {build_id}"
        )
        .insert()
        .await?;
    }
    let pull_id = pull.id;
    db::query!("UPDATE builds SET base_branch = 'release-1', pr_number = 3 WHERE id = {pull_id}").update().await?;

    retention::prune(None, retention::RETENTION_DAYS, false).await?;
    assert!(blob_of(&release).await.is_some(), "the release branch's baseline stays");
    assert!(blob_of(&feature).await.is_none(), "a feature branch's baseline goes with its last build");
    Ok(())
}

/// `blobs:check` finds a blob a snapshot needs that's gone from the store, and passes while every one is there.
#[laravel::test]
async fn the_blob_check_finds_a_snapshots_file_missing_from_the_store(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let kept = build(&app, &token, "kept", [10, 20, 30]).await;
    // The bucket is shared by every test, and blobs by their bytes: the one deleted is a colour no other test uses.
    let unique = laravel::str::uuid7().into_bytes();
    let lost = build(&app, &token, "lost", [unique[13], unique[14], unique[15]]).await;
    let (kept, lost) = (blob_of(&kept).await.unwrap().sha256, blob_of(&lost).await.unwrap().sha256);
    app.command("blobs:check").await.assert_successful().assert_output_contains("every blob a snapshot needs");

    store.delete(&lost).await?;
    let missing = retention::missing_blobs(&store).await?;
    assert!(missing.contains(&lost) && !missing.contains(&kept), "{missing:?}");
    app.command("blobs:check").await.assert_failed().assert_error_output_contains(&lost);

    // A source whose row says it was never uploaded. Its pages here are another file's images, as a document's are its
    // render's.
    let snapshot = Snapshot::query().filter(Snapshot::source_blob.eq(lost.clone())).first().await?.unwrap();
    let (id, build_id) = (snapshot.id, snapshot.build_id);
    db::query!("UPDATE blobs SET uploaded_at = NULL WHERE sha256 = {lost}").update().await?;
    db::query!("UPDATE snapshot_pages SET head_image = {kept} WHERE snapshot_id = {id}").update().await?;
    let reported = || async { retention::missing_blobs(&store).await.map(|m| m.contains(&lost)) };
    assert!(reported().await?, "the build needed it");

    // A snapshot that failed in the client was never asked for its file.
    db::query!("UPDATE snapshots SET error = 'the client couldn''t read it' WHERE id = {id}").update().await?;
    assert!(!reported().await?, "a failed snapshot");
    db::query!("UPDATE snapshots SET error = NULL WHERE id = {id}").update().await?;

    // A document whose render was drawn from another file with the same fingerprint: never asked for its own. A
    // render drawn from this very file needed it.
    for (from, excused) in [(&kept, true), (&lost, false)] {
        let render: i64 = db::query!(
            "INSERT INTO renders (source_fingerprint, renderer, source_blob, state) \
             VALUES ('fp', 'pdfium', {from}, 'done') RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        db::query!("UPDATE snapshots SET render_id = {render} WHERE id = {id}").update().await?;
        assert_eq!(!reported().await?, excused, "a render drawn from {from}");
    }
    db::query!("UPDATE snapshots SET render_id = NULL WHERE id = {id}").update().await?;

    // A build still receiving may not have sent it yet.
    db::query!("UPDATE builds SET state = 'receiving' WHERE id = {build_id}").update().await?;
    assert!(!reported().await?, "a build still receiving");
    // A build that failed after it finalized needed it; one that failed before (nothing arrived) never got it.
    db::query!("UPDATE builds SET state = 'failed', finalized_at = now() WHERE id = {build_id}").update().await?;
    assert!(reported().await?, "failed after finalizing");
    db::query!("UPDATE builds SET finalized_at = NULL WHERE id = {build_id}").update().await?;
    assert!(!reported().await?, "failed before finalizing");
    Ok(())
}
