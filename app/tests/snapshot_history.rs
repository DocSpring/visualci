//! A snapshot's history page (sc-12364): the builds that added, changed or removed it, newest first, each with who
//! decided it and its image then. Builds that left it unchanged aren't steps.

use app::models::{Build, Organization, Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A 200x150 white image with a square of this colour.
fn png(rgb: [u8; 3]) -> Vec<u8> {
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
const YELLOW: [u8; 3] = [255, 255, 0];
const CYAN: [u8; 3] = [0, 255, 255];

/// A finished CI build of these images on `branch` (a pull request's, off main, unless it's main).
async fn build(app: &Application, token: &str, branch: &str, commit: &str, files: &[(&str, [u8; 3])]) -> Build {
    let auth = format!("Bearer {token}");
    let mut body = json!({ "commit": commit, "branch": branch, "parent_commits": ["m1"] });
    if branch != "main" {
        body["base_branch"] = json!("main");
        body["pr_number"] = json!(commit.len());
    }
    let created = app.post("/api/v1/builds").header("authorization", &auth).json(body).await;
    created.assert_ok();
    let id = created.json()["id"].as_str().unwrap().to_string();
    let mut list = Vec::new();
    let mut bodies = Vec::new();
    for (name, rgb) in files {
        let bytes = png(*rgb);
        list.push(json!({
            "name": name, "kind": "image", "sha256": visualci_core::sha256_hex(&bytes), "size": bytes.len(),
            "content_type": "image/png", "fingerprint": visualci_core::image_hash::fingerprint_bytes(&bytes).unwrap(),
        }));
        bodies.push(bytes);
    }
    let path = format!("/api/v1/builds/{id}/snapshots");
    let registered = app.post(path).header("authorization", &auth).json(json!({ "snapshots": list })).await;
    registered.assert_ok();
    for (s, bytes) in registered.json()["snapshots"].as_array().unwrap().iter().zip(bodies) {
        if let Some(url) = s["upload_url"].as_str() {
            assert!(fixtures::upload(url, "image/png", bytes).await.status().is_success());
        }
    }
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    assert_eq!(done.json()["state"], "completed", "{}", done.text());
    let pid: laravel::str::Uuid = id.parse().unwrap();
    Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
}

async fn person(name: &str) -> laravel::Result<User> {
    let email = format!("{}@example.com", laravel::str::uuid7());
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
}

/// The history of `name` as the page asks for it, from build `b`.
async fn history(app: &Application, org: &Organization, b: &Build, name: &str, who: &User) -> Value {
    let pid = app::domain::snapshots::of_build(b.id).await.unwrap().into_iter().find(|s| s.name == name).unwrap().pid;
    let path = format!("/api/ui/orgs/{}/projects/web/builds/{}/snapshots/{pid}/history", org.slug, b.number);
    let r = app.get(path).acting_as(who).await;
    r.assert_ok();
    r.json()
}

async fn review(app: &Application, org: &Organization, b: &Build, action: &str, who: &User) {
    let path = format!("/api/ui/orgs/{}/projects/web/builds/{}/review", org.slug, b.number);
    let r =
        app.post(path).acting_as(who).header("sec-fetch-site", "same-origin").json(json!({ "action": action })).await;
    r.assert_ok();
}

#[laravel::test]
async fn each_build_that_changed_it_with_who_decided_and_its_image(app: Application) -> laravel::Result<()> {
    Box::pin(steps(app)).await
}

async fn steps(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project: Project = fixtures::project(&org, "web").await?;
    let token = fixtures::project_token(&project).await?;
    let ada = person("Ada").await?;
    fixtures::member(&org, &ada, "admin").await?;

    let first = build(&app, &token, "main", "m1", &[("web/a", RED), ("web/b", BLUE)]).await;
    // Unchanged: not a step
    build(&app, &token, "main", "m2", &[("web/a", RED), ("web/b", BLUE)]).await;
    let approved = build(&app, &token, "green", "g1", &[("web/a", GREEN), ("web/b", BLUE)]).await;
    review(&app, &org, &approved, "approve", &ada).await;
    let rejected = build(&app, &token, "yellow", "y12", &[("web/a", YELLOW), ("web/b", BLUE)]).await;
    review(&app, &org, &rejected, "reject", &ada).await;
    let waiting = build(&app, &token, "cyan", "c123", &[("web/a", CYAN), ("web/b", BLUE)]).await;

    let h = history(&app, &org, &waiting, "web/a", &ada).await;
    let steps = h["steps"].as_array().unwrap();
    let builds: Vec<i64> = steps.iter().map(|s| s["build"].as_i64().unwrap()).collect();
    let numbers = [waiting.number, rejected.number, approved.number, first.number].map(i64::from);
    assert_eq!(builds, numbers, "newest first, without the unchanged build: {h}");
    assert_eq!(steps[0]["state"], "changed");
    assert_eq!(steps[0]["review"], Value::Null);
    assert_eq!(steps[0]["decided"], Value::Null, "nobody has decided it yet");
    assert_eq!(steps[0]["branch"], "cyan");
    assert_eq!(steps[1]["decided"], json!({ "kind": "review", "action": "reject", "by": "Ada" }));
    assert_eq!(steps[2]["decided"], json!({ "kind": "review", "action": "approve", "by": "Ada" }));
    assert_eq!(steps[3]["state"], "added");
    assert_eq!(steps[3]["decided"], json!({ "kind": "automatic" }), "main's first build is approved without review");
    for s in steps {
        assert!(s["image"]["url"].as_str().is_some_and(|u| !u.is_empty()), "each step has its image: {s}");
        assert_eq!(s["image"]["width"], 200);
    }
    assert_eq!(h["more"], false);
    assert_eq!(h["snapshot"]["name"], "web/a");

    // Added once and never changed: one step
    let once = history(&app, &org, &waiting, "web/b", &ada).await;
    let once: Vec<i64> = once["steps"].as_array().unwrap().iter().map(|s| s["build"].as_i64().unwrap()).collect();
    assert_eq!(once, [i64::from(first.number)]);

    // Someone outside the organization doesn't see a private project's history
    let stranger = person("Stranger").await?;
    let pid = app::domain::snapshots::of_build(waiting.id).await?.into_iter().find(|s| s.name == "web/a").unwrap().pid;
    let path = format!("/api/ui/orgs/{}/projects/web/builds/{}/snapshots/{pid}/history", org.slug, waiting.number);
    assert_eq!(app.get(path).acting_as(&stranger).await.status(), 404);
    let project_id = project.id;
    let public: Option<bool> = db::query!("SELECT public FROM projects WHERE id = {project_id}").scalar().await?;
    assert_eq!(public, Some(false), "the fixture project is private");
    Ok(())
}
