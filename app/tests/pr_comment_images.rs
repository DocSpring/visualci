//! The pull request comment's images (sc-8784): a changed page shows its overlay with the changes boxed and a before
//! and after close-up of the largest change, made once per diff and remembered.

use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A white page with a coloured square: a small change in a larger page.
fn png(rgb: [u8; 3]) -> Vec<u8> {
    let mut img = image::RgbImage::from_pixel(800, 600, image::Rgb([255, 255, 255]));
    for x in 390..410 {
        for y in 290..310 {
            img.put_pixel(x, y, image::Rgb(rgb));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A finished CI build of one image on main.
async fn build(app: &Application, token: &str, commit: &str, parents: &[&str], rgb: [u8; 3]) -> Value {
    let auth = format!("Bearer {token}");
    let created = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": commit, "branch": "main", "parent_commits": parents }))
        .await
        .json()
        .clone();
    let id = created["id"].as_str().unwrap().to_string();
    let bytes = png(rgb);
    let snapshot = json!({
        "name": "home", "kind": "image", "sha256": visualci_core::sha256_hex(&bytes), "size": bytes.len(),
        "content_type": "image/png", "fingerprint": visualci_core::image_hash::fingerprint_bytes(&bytes).unwrap(),
    });
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [snapshot] }))
        .await;
    registered.assert_ok();
    if let Some(url) = registered.json()["snapshots"][0]["upload_url"].as_str() {
        let r = reqwest::Client::new().put(url).header("content-type", "image/png").body(bytes).send().await.unwrap();
        assert!(r.status().is_success());
    }
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await.json().clone();
    assert_eq!(done["state"], "completed", "{done}");
    done
}

#[laravel::test]
async fn a_changed_page_shows_its_changes_boxed_and_a_closeup(app: Application) -> laravel::Result<()> {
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
    // Colours of this run's own, so its diff is its own: diffs are shared by identical images, and an earlier run's
    // project would keep a shared one from the purge
    let tint = laravel::str::uuid7().as_bytes()[15] % 200;
    let (old, new) = ([255, tint, 0], [0, tint, 255]);
    build(&app, &token, "aaa111", &[], old).await;
    let changed = build(&app, &token, "bbb222", &["aaa111"], new).await;
    let number = changed["number"].as_i64().unwrap();
    db::query!("UPDATE builds SET pr_number = 5 WHERE project_id = {project_id} AND number = {number}")
        .update()
        .await?;

    let suites = app::forge::pr_comment::suites(&project, &org, 5).await?;
    let change = &suites[0].changes[0];
    assert_eq!((change.name.as_str(), change.state.as_str()), ("home", "changed"));
    let boxed = change.boxed.clone().expect("the page with its change boxed");
    let (zoom_before, zoom_after) = change.closeup.clone().expect("the close-ups");
    let after = change.after.clone().expect("the full after image, linked");
    assert_ne!(boxed, after);
    assert_ne!(zoom_before, zoom_after);

    // Remembered by diff: the boxed page has the box colour, and the close-ups show the square's two colours
    let diff_id: i64 = db::query!(
        "SELECT sp.diff_id FROM snapshot_pages sp JOIN snapshots s ON s.id = sp.snapshot_id \
         JOIN builds b ON b.id = s.build_id WHERE b.project_id = {project_id} AND b.number = {number}"
    )
    .scalar()
    .await?
    .expect("a diff");
    let kept: Option<serde_json::Value> =
        db::query!("SELECT comment_images FROM diffs WHERE id = {diff_id}").scalar().await?;
    let kept = kept.expect("the images kept on the diff");
    assert_eq!((&kept["moved"], &kept["rows"], &kept["version"]), (&json!(false), &json!(null), &json!(2)));
    let shas: Vec<String> = serde_json::from_value(kept["shas"].clone()).unwrap();
    assert_eq!(shas.len(), 3);
    let store = app::storage::BlobStore::current().await?;
    let decode = |bytes: Vec<u8>| visualci_core::image_hash::decode(&bytes).unwrap().to_rgba8();
    let page = decode(store.get(&shas[0]).await?);
    assert_eq!(page.dimensions(), (640, 480), "scaled to the comment's width");
    assert!(page.pixels().any(|p| p.0 == [223, 0, 163, 255]), "a box in the region colour");
    let has = |img: &image::RgbaImage, rgb: [u8; 3]| img.pixels().any(|p| p.0 == [rgb[0], rgb[1], rgb[2], 255]);
    let (before, after) = (decode(store.get(&shas[1]).await?), decode(store.get(&shas[2]).await?));
    assert!(has(&before, old) && !has(&before, new), "the close-up before has the old colour");
    assert!(has(&after, new) && !has(&after, old), "the close-up after has the new colour");
    assert!(before.width() > 96, "enlarged: {:?}", before.dimensions());

    // A second post uses the images kept on the diff: here, swapped, so a fresh render would show
    let swapped = json!({ "shas": [shas[1], shas[0], shas[2]], "moved": false, "version": 2 });
    db::query!("UPDATE diffs SET comment_images = {swapped} WHERE id = {diff_id}").update().await?;
    let again = app::forge::pr_comment::suites(&project, &org, 5).await?;
    let boxed = again[0].changes[0].boxed.clone().unwrap();
    assert!(boxed.contains(&shas[1]), "the kept images, not a new render: {boxed}");

    // Images retention deleted are made again
    let gone = &shas[1];
    db::query!("DELETE FROM blobs WHERE sha256 = {gone}").delete().await?;
    let again = app::forge::pr_comment::suites(&project, &org, 5).await?;
    let boxed = again[0].changes[0].boxed.clone().unwrap();
    assert!(boxed.contains(&shas[0]), "made again: {boxed}");
    let kept: Option<serde_json::Value> =
        db::query!("SELECT comment_images FROM diffs WHERE id = {diff_id}").scalar().await?;
    let kept: Vec<String> = serde_json::from_value(kept.unwrap()["shas"].clone()).unwrap();
    assert_eq!(kept[0], shas[0]);

    // None remembered by an earlier version (which made no images for a page too big to decode whole) is tried
    // again, and so are images it made without the rows a tall page's image shows (sc-10986)
    let old = json!({ "shas": [], "moved": false });
    db::query!("UPDATE diffs SET comment_images = {old} WHERE id = {diff_id}").update().await?;
    let again = app::forge::pr_comment::suites(&project, &org, 5).await?;
    assert!(again[0].changes[0].boxed.is_some(), "an earlier version's none is made again");

    // A page that can't have any (an overlay that won't decode, or too big and won't stream) is kept as none: no
    // image, and no new render each time the comment is posted (sc-10636)
    let none = json!({ "shas": [], "moved": false, "version": 2 });
    db::query!("UPDATE diffs SET comment_images = {none} WHERE id = {diff_id}").update().await?;
    let again = app::forge::pr_comment::suites(&project, &org, 5).await?;
    assert!(again[0].changes[0].boxed.is_none() && again[0].changes[0].closeup.is_none());
    let still: Option<serde_json::Value> =
        db::query!("SELECT comment_images FROM diffs WHERE id = {diff_id}").scalar().await?;
    assert_eq!(still.unwrap()["shas"], json!([]), "not made again");
    // A change to the whole image, kept as its before and after side by side, shows as one with no close-up
    let whole = json!({ "shas": [kept[0]], "moved": false, "whole": true, "version": 2 });
    db::query!("UPDATE diffs SET comment_images = {whole} WHERE id = {diff_id}").update().await?;
    let again = app::forge::pr_comment::suites(&project, &org, 5).await?;
    assert!(again[0].changes[0].whole && again[0].changes[0].boxed.is_some() && again[0].changes[0].closeup.is_none());
    let back = json!({ "shas": kept, "moved": false, "version": 2 });
    db::query!("UPDATE diffs SET comment_images = {back} WHERE id = {diff_id}").update().await?;

    // A project's purge deletes its comment images with its other images
    db::query!("UPDATE projects SET deleted_at = now() - interval '8 days' WHERE id = {project_id}").update().await?;
    db::query!("UPDATE blobs SET updated_at = now() - interval '2 days', created_at = now() - interval '2 days'")
        .update()
        .await?;
    db::query!("UPDATE diffs SET created_at = now() - interval '2 days', used_at = NULL WHERE id = {diff_id}")
        .update()
        .await?;
    app::domain::project_deletion::purge(project_id, Some(&store)).await?.expect("purged");
    let left: Option<i64> = db::query!("SELECT count(*) FROM blobs WHERE sha256 IN ({...kept})").scalar().await?;
    assert_eq!(left, Some(0), "the comment images went with the project");
    Ok(())
}
