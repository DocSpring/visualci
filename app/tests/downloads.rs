//! Bulk downloads (sc-8869): a build's images as one tar.zst, filtered by state, sides and glob, reused within the
//! hour, deleted by retention after a day, and only for the build's own project.

use app::domain::downloads;
use app::models::{Download, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn png(rgb: [u8; 3]) -> Vec<u8> {
    // Big enough that the changed square, with the crop's margin, is smaller than the image.
    let mut img = image::RgbImage::from_pixel(200, 150, image::Rgb([255, 255, 255]));
    for x in 90..110 {
        for y in 60..80 {
            img.put_pixel(x, y, image::Rgb(rgb));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

async fn project_token() -> laravel::Result<String> {
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    project_token_in(&org).await
}

/// A token for a new project `web` in this organization.
async fn project_token_in(org: &app::models::Organization) -> laravel::Result<String> {
    let project = fixtures::project(org, "web").await?;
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

/// A finished build of these images on main.
async fn build(app: &Application, token: &str, commit: &str, parents: &[&str], files: &[(&str, [u8; 3])]) -> Value {
    let auth = format!("Bearer {token}");
    let created = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": commit, "branch": "main", "parent_commits": parents }))
        .await
        .json()
        .clone();
    let id = created["id"].as_str().unwrap().to_string();
    let mut list = Vec::new();
    let mut bodies = Vec::new();
    for (name, rgb) in files {
        let bytes = png(*rgb);
        let sha = visualci_core::sha256_hex(&bytes);
        list.push(json!({
            "name": name, "kind": "image", "sha256": sha, "size": bytes.len(), "content_type": "image/png",
            "fingerprint": visualci_core::image_hash::fingerprint_bytes(&bytes).unwrap(),
        }));
        bodies.push(bytes);
    }
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": list }))
        .await;
    registered.assert_ok();
    let registered = registered.json().clone();
    for (s, bytes) in registered["snapshots"].as_array().unwrap().iter().zip(bodies) {
        if let Some(url) = s["upload_url"].as_str() {
            let r =
                reqwest::Client::new().put(url).header("content-type", "image/png").body(bytes).send().await.unwrap();
            assert!(r.status().is_success());
        }
    }
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await.json().clone();
    assert_eq!(done["state"], "completed", "{done}");
    done
}

#[laravel::test]
async fn a_builds_changed_images_download_as_one_archive(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let auth = format!("Bearer {token}");
    build(&app, &token, "A", &[], &[("web/a", RED), ("web/b", BLUE), ("other/c", RED)]).await;
    let b = build(&app, &token, "B", &["A"], &[("web/a", GREEN), ("web/b", BLUE), ("other/c", BLUE)]).await;

    // The changed snapshots under web/, by build number: the job runs inline in tests.
    let r = app
        .post(format!("/api/v1/builds/{}/downloads", b["number"]))
        .header("authorization", &auth)
        .json(json!({ "glob": "web/**", "sides": ["head", "regions"] }))
        .await;
    r.assert_ok();
    let first = r.json().clone();
    assert_eq!(first["state"], "ready", "{first}");
    assert_eq!(first["summary"]["snapshots"], 1, "only web/a changed under web/: {first}");
    assert_eq!(first["files"], 3, "head, regions and the manifest: {first}");
    assert_eq!(first["filter"], json!({ "state": "changed", "sides": ["head", "regions"], "glob": "web/**" }));

    let bytes = reqwest::get(first["url"].as_str().unwrap()).await.unwrap().bytes().await.unwrap();
    let mut files = std::collections::BTreeMap::new();
    visualci_core::bundle::for_each_entry(bytes.as_ref(), 64 << 20, |path, bytes| {
        files.insert(path.to_string(), bytes);
        Ok::<_, ()>(())
    })
    .unwrap();
    assert_eq!(files.keys().collect::<Vec<_>>(), ["manifest.json", "web/a/head.png", "web/a/regions.png"]);
    assert_eq!(files["web/a/head.png"], png(GREEN));
    let regions = image::load_from_memory(&files["web/a/regions.png"]).unwrap();
    assert!(regions.width() < 200 && regions.height() < 150, "cropped to the change");
    let manifest: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
    assert_eq!(manifest["snapshots"][0]["name"], "web/a");
    assert_eq!(manifest["snapshots"][0]["pages"][0]["files"].as_array().unwrap().len(), 2);
    assert!(manifest["snapshots"][0]["pages"][0]["changed_fraction"].as_f64().unwrap() > 0.0, "{manifest}");

    // Every unchanged snapshot, by id: base, head and no diff.
    let unchanged = app
        .post(format!("/api/v1/builds/{}/downloads", b["id"].as_str().unwrap()))
        .header("authorization", &auth)
        .json(json!({ "state": "unchanged" }))
        .await
        .json()
        .clone();
    assert_eq!(
        (unchanged["summary"]["snapshots"].clone(), unchanged["files"].clone()),
        (json!(1), json!(3)),
        "{unchanged}"
    );

    // The same filter within the hour: the same download, not built again.
    let again = app
        .post(format!("/api/v1/builds/%23{}/downloads", b["number"]))
        .header("authorization", &auth)
        .json(json!({ "glob": "web/**", "sides": ["regions", "head"] }))
        .await
        .json()
        .clone();
    assert_eq!(again["id"], first["id"]);
    let shown =
        app.get(format!("/api/v1/downloads/{}", first["id"].as_str().unwrap())).header("authorization", &auth).await;
    shown.assert_ok();
    assert_eq!(shown.json()["state"], "ready");

    // A filter it doesn't know is refused, saying why.
    let r = app
        .post(format!("/api/v1/builds/{}/downloads", b["number"]))
        .header("authorization", &auth)
        .json(json!({ "state": "new" }))
        .await;
    r.assert_status(400);
    assert!(r.text().contains("state must be one of"), "{}", r.text());

    // After a day, retention deletes the download and its archive.
    let pid: laravel::str::Uuid = first["id"].as_str().unwrap().parse().unwrap();
    let d = Download::query().filter(Download::pid.eq(pid)).first().await?.unwrap();
    let (id, key) = (d.id, d.object_key.clone().unwrap());
    db::query!("UPDATE downloads SET created_at = now() - interval '25 hours' WHERE id = {id}").update().await?;
    assert_eq!(downloads::prune(Some(&store)).await?, 1);
    assert_eq!(reqwest::get(store.object_url(&key)).await.unwrap().status().as_u16(), 404);
    Ok(())
}

#[laravel::test]
async fn another_projects_token_can_not_download_a_build(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let b = build(&app, &token, "A", &[], &[("web/a", RED)]).await;
    let other = project_token().await?;
    let auth = format!("Bearer {other}");
    let r = app
        .post(format!("/api/v1/builds/{}/downloads", b["id"].as_str().unwrap()))
        .header("authorization", &auth)
        .json(json!({}))
        .await;
    r.assert_status(404);
    let r = app
        .post(format!("/api/v1/builds/{}/downloads", b["number"]))
        .header("authorization", &auth)
        .json(json!({}))
        .await;
    r.assert_status(404);
    Ok(())
}

/// A project builds at most three downloads at once, and a download is built once even when its job runs twice.
#[laravel::test]
async fn downloads_are_limited_per_project_and_built_once(app: Application) -> laravel::Result<()> {
    Box::pin(limited_and_once(app)).await
}

async fn limited_and_once(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let auth = format!("Bearer {token}");
    let b = build(&app, &token, "A", &[], &[("web/a", RED)]).await;
    let number = b["number"].clone();

    // Ready now (the job runs inline): building it again does nothing.
    let first = app
        .post(format!("/api/v1/builds/{number}/downloads"))
        .header("authorization", &auth)
        .json(json!({ "state": "all" }))
        .await;
    assert_eq!(first.json()["state"], "ready");
    let pid: laravel::str::Uuid = first.json()["id"].as_str().unwrap().parse().unwrap();
    let mut d = Download::query().filter(Download::pid.eq(pid)).first().await?.unwrap();
    d.state = "pending".to_string();
    downloads::build(d, &app::storage::BlobStore::current().await?).await?;
    let again = Download::query().filter(Download::pid.eq(pid)).first().await?.unwrap();
    assert_eq!((again.state.as_str(), again.files), ("ready", first.json()["files"].as_i64().unwrap() as i32));

    // A failed download is the answer for a while, with its error, rather than a new one at each request (sc-11797);
    // once it's older than that, a request starts another.
    let failed_filter = json!({ "state": "changed" });
    let r = app
        .post(format!("/api/v1/builds/{number}/downloads"))
        .header("authorization", &auth)
        .json(failed_filter.clone())
        .await;
    let failed_pid = r.json()["id"].as_str().unwrap().to_string();
    let failed_id: laravel::str::Uuid = failed_pid.parse().unwrap();
    db::query!("UPDATE downloads SET state = 'failed', error = 'the store went away' WHERE pid = {failed_id}")
        .update()
        .await?;
    let again = app
        .post(format!("/api/v1/builds/{number}/downloads"))
        .header("authorization", &auth)
        .json(failed_filter.clone())
        .await;
    assert_eq!(
        (again.json()["id"].as_str(), again.json()["state"].as_str()),
        (Some(failed_pid.as_str()), Some("failed"))
    );
    assert_eq!(again.json()["error"], "the store went away");
    db::query!("UPDATE downloads SET updated_at = now() - interval '6 minutes' WHERE pid = {failed_id}")
        .update()
        .await?;
    let retried =
        app.post(format!("/api/v1/builds/{number}/downloads")).header("authorization", &auth).json(failed_filter).await;
    assert_ne!(retried.json()["id"].as_str(), Some(failed_pid.as_str()), "a failure older than that is retried");

    // Three still building: a fourth waits.
    let build_id = Download::query().filter(Download::pid.eq(pid)).first().await?.unwrap().build_id;
    for i in 0..3 {
        let key = format!("busy-{i}");
        db::query!(
            "INSERT INTO downloads (pid, build_id, filter, filter_key, state) \
             VALUES (gen_random_uuid(), {build_id}, '{{}}', {key}, 'building')"
        )
        .insert()
        .await?;
    }
    let r = app
        .post(format!("/api/v1/builds/{number}/downloads"))
        .header("authorization", &auth)
        .json(json!({ "state": "added" }))
        .await;
    r.assert_status(429);
    assert!(r.text().contains("at most 3 at once"), "{}", r.text());
    Ok(())
}

/// VISUALCI-PROD-SERVER-7 and -8: the request never builds the archive or waits on it. With a worker that hasn't run
/// the job yet (a faked queue), the request answers at once with the download pending and its progress, and the job is
/// queued; once the job has run, the answer is ready and shows no progress.
#[laravel::test]
async fn a_download_is_built_on_a_worker_and_shows_its_progress(app: Application) -> laravel::Result<()> {
    Box::pin(built_on_a_worker(app)).await
}

async fn built_on_a_worker(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let auth = format!("Bearer {token}");
    build(&app, &token, "A", &[], &[("web/a", RED), ("web/b", BLUE)]).await;
    let b = build(&app, &token, "B", &["A"], &[("web/a", GREEN), ("web/b", GREEN)]).await;

    let queue = laravel::queue::fake();
    let started = std::time::Instant::now();
    let r = app
        .post(format!("/api/v1/builds/{}/downloads", b["number"]))
        .header("authorization", &auth)
        .json(json!({ "sides": ["base", "head", "diff"] }))
        .await;
    r.assert_ok();
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "the request didn't wait on the archive");
    let pending = r.json().clone();
    assert_eq!(pending["state"], "pending", "{pending}");
    assert_eq!(pending["progress"], json!({ "files": 0, "total": null }), "{pending}");
    assert!(pending["url"].is_null(), "{pending}");
    queue.assert_pushed_times::<app::jobs::build_download::BuildDownload>(1);
    drop(queue);

    // The worker runs it: it counts its files first (two pages, three sides each, and the manifest), then ends ready.
    let pid: laravel::str::Uuid = pending["id"].as_str().unwrap().parse().unwrap();
    let d = Download::query().filter(Download::pid.eq(pid)).first().await?.unwrap();
    downloads::build(d, &store).await?;
    let done = Download::query().filter(Download::pid.eq(pid)).first().await?.unwrap();
    assert_eq!((done.state.as_str(), done.files, done.files_done, done.files_total), ("ready", 7, 7, Some(7)));
    let shown = app.get(format!("/api/v1/downloads/{pid}")).header("authorization", &auth).await.json().clone();
    assert_eq!(shown["state"], "ready", "{shown}");
    assert!(shown["progress"].is_null(), "{shown}");

    // A download part-way through shows how far it has got.
    let id = done.id;
    db::query!("UPDATE downloads SET state = 'building', files_done = 3 WHERE id = {id}").update().await?;
    let building = app.get(format!("/api/v1/downloads/{pid}")).header("authorization", &auth).await.json().clone();
    assert_eq!(building["progress"], json!({ "files": 3, "total": 7 }), "{building}");
    Ok(())
}

#[laravel::test]
async fn a_member_downloads_from_the_build_page(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let org = fixtures::organization("page-dl").await?;
    let token = project_token_in(&org).await?;
    build(&app, &token, "A", &[], &[("web/a", RED)]).await;
    let b = build(&app, &token, "B", &["A"], &[("web/a", GREEN)]).await;
    let reader =
        create!(User { pid: laravel::str::uuid7(), name: "Rea", email: "rea@example.com", staff: false }).await?;
    fixtures::member(&org, &reader, "read").await?;
    let path = format!("/api/ui/orgs/page-dl/projects/web/builds/{}/downloads", b["number"]);

    // A read-only member may: it's a read of what they can already see.
    let r = app.post(&path).acting_as(&reader).header("sec-fetch-site", "same-origin").json(json!({})).await;
    r.assert_ok();
    let first = r.json().clone();
    assert_eq!((first["state"].clone(), first["summary"]["snapshots"].clone()), (json!("ready"), json!(1)), "{first}");
    assert!(first["url"].as_str().is_some(), "{first}");
    let shown = app
        .get(format!("/api/ui/orgs/page-dl/projects/web/downloads/{}", first["id"].as_str().unwrap()))
        .acting_as(&reader)
        .await;
    shown.assert_ok();
    assert_eq!(shown.json()["id"], first["id"]);

    // Someone outside the organization may not, and nobody signed out.
    let stranger =
        create!(User { pid: laravel::str::uuid7(), name: "Sam", email: "sam@example.com", staff: false }).await?;
    let refused = app.post(&path).acting_as(&stranger).header("sec-fetch-site", "same-origin").json(json!({})).await;
    assert!(refused.status().as_u16() >= 400, "a stranger got {}", refused.status());
    let signed_out = app.post(&path).header("sec-fetch-site", "same-origin").json(json!({})).await;
    assert!(signed_out.status().as_u16() >= 400, "signed out got {}", signed_out.status());
    Ok(())
}
