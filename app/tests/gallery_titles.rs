//! visualci.yml's `gallery.entries`: each published image's title and description are in the manifest; a build that
//! sends a screenshot the gallery publishes with no title says so in its warnings, or with `gallery.strict` fails.

use app::models::{Build, Organization};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(8, 6, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A CI build on main of one image per name, with this `gallery` section, finalized: the finalize response's JSON.
async fn build(app: &Application, token: &str, commit: &str, gallery: Value, names: &[&str]) -> Value {
    let auth = format!("Bearer {token}");
    let created = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": commit, "branch": "main", "mode": "ci", "config": { "gallery": gallery } }))
        .await;
    created.assert_ok();
    let id = created.json()["id"].as_str().unwrap().to_string();
    let files: Vec<(String, Vec<u8>)> =
        names.iter().enumerate().map(|(i, n)| ((*n).to_string(), png([i as u8, 9, 9]))).collect();
    let list: Vec<Value> = files
        .iter()
        .map(|(name, bytes)| {
            json!({
                "name": name, "kind": "image", "sha256": visualci_core::sha256_hex(bytes), "size": bytes.len(),
                "content_type": "image/png",
                "fingerprint": visualci_core::image_hash::fingerprint_bytes(bytes).unwrap(),
            })
        })
        .collect();
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": list }))
        .await;
    registered.assert_ok();
    for (s, (_, bytes)) in registered.json()["snapshots"].as_array().unwrap().iter().zip(files) {
        if let Some(url) = s["upload_url"].as_str() {
            assert!(fixtures::upload(url, "image/png", bytes).await.status().is_success());
        }
    }
    app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await.json().clone()
}

#[laravel::test]
async fn entries_title_the_manifest_and_untitled_screenshots_warn_or_fail(app: Application) -> laravel::Result<()> {
    Box::pin(titles(app)).await
}

async fn titles(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let org: Organization =
        fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "web").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    let gallery = |strict: bool| {
        json!({
            "groups": [{ "name": "Web", "include": ["web/**"] }],
            "entries": {
                "web/billing-*": { "title": "Billing", "description": "Plans and credits." },
                "web/billing-dark": { "title": "Billing, dark" },
            },
            "strict": strict,
        })
    };

    // Titled by the longest matching key (an exact name first), one untitled: a warning names it.
    let names = ["web/billing-light", "web/billing-dark", "web/newSession", "private/x"];
    let done = build(&app, &token, "A", gallery(false), &names).await;
    assert_eq!(done["state"], "completed", "{done}");
    let pid: laravel::str::Uuid = done["id"].as_str().unwrap().parse().unwrap();
    let a = Build::query().filter(Build::pid.eq(pid)).first().await?.unwrap();
    let warnings = app::domain::build_settings::warnings_of(&project, &a);
    let untitled: Vec<&String> = warnings.iter().filter(|w| w.contains("gallery.entries")).collect();
    assert_eq!(untitled.len(), 1, "{warnings:?}");
    assert!(untitled[0].starts_with("1 screenshot the gallery publishes has no title"), "{}", untitled[0]);
    assert!(untitled[0].contains("`web/newSession`") && !untitled[0].contains("private/x"), "{}", untitled[0]);

    let m: Value = app.get(format!("/g/{}/web/gallery.json", org.slug)).await.json().clone();
    let items = m["groups"][0]["items"].as_array().unwrap();
    let item = |name: &str| items.iter().find(|i| i["name"] == name).unwrap_or_else(|| panic!("{name} in {m}"));
    assert_eq!(item("web/billing-light")["title"], "Billing");
    assert_eq!(item("web/billing-light")["description"], "Plans and credits.");
    assert_eq!(item("web/billing-dark")["title"], "Billing, dark");
    assert!(item("web/billing-dark").get("description").is_none(), "the exact entry has none: {m}");
    assert!(item("web/newSession").get("title").is_none(), "{m}");

    // gallery.strict: the build fails, naming the untitled screenshot, and publishes nothing new.
    let failed = build(&app, &token, "B", gallery(true), &names).await;
    assert_eq!(failed["state"], "failed", "{failed}");
    assert_eq!(failed["error_code"], "gallery_untitled", "{failed}");
    assert!(failed["error"].as_str().unwrap().contains("`web/newSession`"), "{failed}");

    // Every screenshot titled: strict passes, with no warning.
    let mut all = gallery(true);
    all["entries"]["web/newSession"] = json!({ "title": "New session" });
    let ok = build(&app, &token, "C", all, &names).await;
    assert_eq!(ok["state"], "completed", "{ok}");
    assert!(
        !ok["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("gallery.entries")),
        "{ok}"
    );
    Ok(())
}
