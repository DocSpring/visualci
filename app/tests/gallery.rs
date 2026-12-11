//! Public galleries: only the approved default-branch version of a screenshot a `gallery` group includes is served,
//! at one stable URL each, with a manifest that doesn't change unless the images do. Each image served adds a credit
//! to its project's row for the day; a 304, a 404 or a URL with a query costs nothing.

use app::domain::{gallery, reviews};
use app::models::{Build, CreditTransaction, Organization, Project};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

pub(crate) fn png(rgb: [u8; 3]) -> Vec<u8> {
    png_sized(8, 6, rgb)
}

fn png_sized(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(width, height, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A phone-like shot: rows of text-like marks on a plain background, which PNG keeps losslessly and a WebP shrinks.
fn busy_png(width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(width, height, |x, y| {
        let ink = (y / 12) % 3 != 2 && (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) % 7 < 3;
        if ink { image::Rgb([30, 30, (x % 64) as u8]) } else { image::Rgb([250, 250, 250]) }
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const PURPLE: [u8; 3] = [128, 0, 128];

/// Where a test build ran: its commit, branch and parents, its environment, and the gallery environment its
/// visualci.yml names (none: `ci`).
struct Built<'a> {
    name: &'a str,
    commit: &'a str,
    branch: &'a str,
    parents: &'a [&'a str],
    environment: &'a str,
    gallery: Option<&'a str>,
}

pub(crate) struct World {
    pub(crate) org: Organization,
    pub(crate) project: Project,
    pub(crate) token: String,
}

pub(crate) async fn world() -> laravel::Result<World> {
    fixtures::blob_store().await?;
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
    Ok(World { org, project, token })
}

impl World {
    /// A finished CI build of these images, with a visualci.yml that publishes `web/**`.
    async fn build(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
    ) -> Build {
        let files: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, rgb)| (*n, png(*rgb))).collect();
        self.build_files(app, commit, branch, parents, &files).await
    }

    /// [`World::build`] with each image's PNG bytes given.
    async fn build_files(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        parents: &[&str],
        files: &[(&str, Vec<u8>)],
    ) -> Build {
        // Boxed: the test's own future would otherwise outgrow a test thread's stack.
        Box::pin(self.build_inner(
            app,
            Built { name: "default", commit, branch, parents, environment: "ci", gallery: None },
            files,
        ))
        .await
    }

    async fn build_inner(&self, app: &Application, at: Built<'_>, files: &[(&str, Vec<u8>)]) -> Build {
        let auth = format!("Bearer {}", self.token);
        let mut gallery = json!({ "groups": [{ "name": "Web", "include": ["web/**"] }] });
        if let Some(env) = at.gallery {
            gallery["environment"] = json!(env);
        }
        let created = app
            .post("/api/v1/builds")
            .header("authorization", &auth)
            .json(json!({
                "name": at.name, "commit": at.commit, "branch": at.branch, "parent_commits": at.parents, "mode": "ci",
                "environment": at.environment, "config": { "gallery": gallery },
            }))
            .await;
        created.assert_ok();
        let id = created.json()["id"].as_str().unwrap().to_string();
        let mut list = Vec::new();
        let mut bodies = Vec::new();
        for (name, bytes) in files {
            let bytes = bytes.clone();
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
        for (s, bytes) in registered.json()["snapshots"].as_array().unwrap().iter().zip(bodies) {
            if let Some(url) = s["upload_url"].as_str() {
                let r = app::testing::fixtures::upload(url, "image/png", bytes).await;
                assert!(r.status().is_success());
            }
        }
        let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
        assert_eq!(done.json()["state"], "completed", "{}", done.text());
        let pid: laravel::str::Uuid = id.parse().unwrap();
        Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
    }

    async fn review(&self, build: Build, action: &str) -> Build {
        Box::pin(reviews::review(build, None, &reviews::Via::default(), action, None, None)).await.unwrap().unwrap()
    }

    /// The project's gallery rows: (rows, credits).
    pub(crate) async fn gallery_credits(&self) -> (usize, i64) {
        let rows = CreditTransaction::query()
            .filter(CreditTransaction::organization_id.eq(self.org.id) & CreditTransaction::kind.eq("gallery"))
            .get()
            .await
            .unwrap();
        (rows.len(), rows.iter().map(|r| -r.amount).sum())
    }
}

pub(crate) fn header(r: &laravel::testing::TestResponse, name: &str) -> String {
    r.header(name).unwrap_or_default().to_string()
}

/// The ETag an image is served with: its SHA-256.
fn etag(rgb: [u8; 3]) -> String {
    format!("\"{}\"", visualci_core::sha256_hex(&png(rgb)))
}

/// The version a gallery URL names for an image: the first 12 hex digits of its SHA-256.
fn version(rgb: [u8; 3]) -> String {
    visualci_core::sha256_hex(&png(rgb))[..12].to_string()
}

#[laravel::test]
async fn only_approved_default_branch_screenshots_in_a_group_are_served(app: Application) -> laravel::Result<()> {
    // On the heap: this test's future is larger than a test thread's stack.
    Box::pin(only_approved_served(app)).await
}

async fn only_approved_served(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let base = format!("/g/{}/web", w.org.slug);
    w.build(&app, "A", "main", &[], &[("web/home", RED), ("web/about", GREEN), ("private/x", BLUE)]).await;

    // The manifest: the group with its two screenshots, nothing outside the globs, cacheable and readable anywhere.
    let m = app.get(format!("{base}.json")).await;
    m.assert_ok();
    assert_eq!(header(&m, "cache-control"), "public, max-age=60, s-maxage=60");
    assert_eq!(header(&m, "access-control-allow-origin"), "*");
    assert_eq!(header(&m, "cross-origin-resource-policy"), "cross-origin");
    let manifest: Value = m.json().clone();
    let urls: Vec<String> = manifest["groups"][0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["url"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(manifest["groups"][0]["name"], "Web");
    assert_eq!(manifest["project"], format!("{}/web", w.org.slug));
    assert_eq!(urls.len(), 2, "{manifest}");
    assert!(urls.iter().all(|u| u.contains("/web/web/")), "{urls:?}");
    // Each URL names its picture's version: the first 12 hex digits of its SHA-256
    let red = version(RED);
    assert!(urls.iter().any(|u| u.ends_with(&format!("/web/web/home.png?v={red}"))), "{urls:?}");
    assert!(manifest["groups"][0]["items"][0]["since"].as_str().unwrap().ends_with("+00:00"), "{manifest}");
    // What shows until each loads (sc-10575): its average colour and a ThumbHash, from the decode processing made.
    for (i, color) in manifest["groups"][0]["items"].as_array().unwrap().iter().zip(["#00ff00", "#ff0000"]) {
        assert_eq!(i["color"], color, "{i}");
        assert!(i["thumbhash"].as_str().is_some_and(|h| h.len() >= 8), "{i}");
    }
    assert_eq!(app.get(format!("{base}.json")).await.text(), m.text(), "the manifest is stable");
    // Its URL in the project's folder, the one galleries are given: ad blockers block `/umami.json` (`/umami.js`).
    let folder = app.get(format!("{base}/gallery.json")).await;
    folder.assert_ok();
    assert_eq!(folder.text(), m.text(), "the same manifest at both URLs");
    assert_eq!(header(&folder, "cache-control"), "public, max-age=60, s-maxage=60");
    assert_eq!(header(&folder, "access-control-allow-origin"), "*");
    for path in ["gallery.jsonx", "gallery@.json", "Gallery.json", "web/gallery.json"] {
        app.get(format!("{base}/{path}")).await.assert_status(404);
    }
    app.get(format!("/g/{}/nope/gallery.json", w.org.slug)).await.assert_status(404);

    // An image: its bytes, a credit, and an ETag that answers a revalidation for free. Without its version, cached for a
    // minute: the URL that always serves the latest picture.
    let home = app.get(format!("{base}/web/home.png")).await;
    home.assert_ok();
    assert_eq!(header(&home, "cache-control"), "public, max-age=60, s-maxage=60");
    assert_eq!(header(&home, "etag"), etag(RED));
    assert_eq!(header(&home, "content-length"), png(RED).len().to_string());
    assert_eq!(header(&home, "content-type"), "image/png");
    assert_eq!(w.gallery_credits().await, (1, 1));
    let again = app.get(format!("{base}/web/home.png")).header("if-none-match", header(&home, "etag")).await;
    again.assert_status(304);

    // Outside the globs or unknown: 404, and free.
    for path in ["private/x.png", "web/missing.png", "web/home.jpg"] {
        app.get(format!("{base}/{path}")).await.assert_status(404);
    }
    // With any other query (a tracking parameter, a version on a manifest): a cached redirect to the URL without it,
    // and free.
    for url in [
        format!("{base}/web/home.png?v={red}&utm_source=x"),
        format!("{base}/web/home.thumb.webp?utm_source=x&a=b"),
        format!("{base}/gallery.json?x"),
        format!("{base}/gallery.json?v={red}"),
    ] {
        let moved = app.get(&url).await;
        moved.assert_status(301);
        assert_eq!(header(&moved, "location"), url.split('?').next().unwrap(), "{url}");
        assert_eq!(header(&moved, "cache-control"), "public, max-age=60, s-maxage=60");
    }
    assert_eq!(header(&app.get(format!("{base}/private/x.png")).await, "cache-control"), "no-store", "never cached");
    app.get(format!("/g/{}/nope.json", w.org.slug)).await.assert_status(404);
    assert_eq!(w.gallery_credits().await, (1, 1));

    // More images the same day add to the project's one row for the day.
    app.get(format!("{base}/web/about.png")).await.assert_ok();
    app.get(format!("{base}/web/home.png")).await.assert_ok();
    assert_eq!(w.gallery_credits().await, (1, 3), "one row for the day");

    // At its own version: cached for good, and a credit like any image served.
    let pinned = app.get(format!("{base}/web/home.png?v={red}")).await;
    pinned.assert_ok();
    assert_eq!(header(&pinned, "etag"), etag(RED));
    assert_eq!(header(&pinned, "cache-control"), "public, max-age=31536000, immutable");
    assert_eq!(w.gallery_credits().await, (1, 4));

    // A pending change keeps the approved image; approving it publishes the new one.
    let b = w.build(&app, "B", "main", &["A"], &[("web/home", BLUE), ("web/about", GREEN), ("private/x", BLUE)]).await;
    assert_eq!(header(&app.get(format!("{base}/web/home.png")).await, "etag"), etag(RED));
    let b = w.review(b, "approve").await;
    assert_eq!(header(&app.get(format!("{base}/web/home.png")).await, "etag"), etag(BLUE));
    // The approval gives the manifest a new version for it, and not for the unchanged one
    let after: Value = app.get(format!("{base}/gallery.json")).await.json().clone();
    let blue = version(BLUE);
    let item = |m: &Value, name: &str| {
        m["groups"][0]["items"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap()["url"].clone()
    };
    assert!(item(&after, "web/home").as_str().unwrap().ends_with(&format!("home.png?v={blue}")), "{after}");
    assert_eq!(item(&after, "web/about"), item(&manifest, "web/about"), "the unchanged picture keeps its URL");
    // The old version's URL never serves the old picture: a short-cached redirect to the current one, and free
    let old = app.get(format!("{base}/web/home.png?v={red}")).await;
    old.assert_status(302);
    assert_eq!(header(&old, "location"), format!("{base}/web/home.png?v={blue}"));
    assert_eq!(header(&old, "cache-control"), "public, max-age=60, s-maxage=60");
    for junk in ["0", "", "zz"] {
        app.get(format!("{base}/web/home.png?v={junk}")).await.assert_status(302);
    }
    let credits = w.gallery_credits().await;
    app.get(format!("{base}/web/home.png?v={blue}"))
        .await
        .assert_ok()
        .assert_header("cache-control", "public, max-age=31536000, immutable");
    assert_eq!(w.gallery_credits().await.1, credits.1 + 1);
    // The approval purges every URL the gallery publishes, the manifests and each picture's (with its thumbnail's,
    // made or not), not only the changed one: a picture approved on another branch reaches this one unchanged
    let mut stale = gallery::stale_urls("https://app.visualci.com", &b).await?;
    stale.sort();
    let at = format!("https://app.visualci.com/g/{}/web", w.org.slug);
    let want = vec![
        format!("{at}.json"),
        format!("{at}/gallery.json"),
        format!("{at}/web/about.png"),
        format!("{at}/web/about.thumb.webp"),
        format!("{at}/web/home.png"),
        format!("{at}/web/home.thumb.webp"),
    ];
    assert_eq!(stale, want);

    // A rejected change keeps it too, and so does a change on another branch.
    let c = w
        .build(&app, "C", "main", &["B", "A"], &[("web/home", PURPLE), ("web/about", GREEN), ("private/x", BLUE)])
        .await;
    w.review(c, "reject").await;
    w.build(&app, "F", "feature", &["B", "A"], &[("web/home", GREEN), ("web/about", GREEN)]).await;
    assert_eq!(header(&app.get(format!("{base}/web/home.png")).await, "etag"), etag(BLUE));

    // Turned off, nothing is served.
    let id = w.project.id;
    db::query!("UPDATE projects SET gallery_enabled = false WHERE id = {id}").update().await?;
    app.get(format!("{base}.json")).await.assert_status(404);
    app.get(format!("{base}/web/home.png")).await.assert_status(404);
    Ok(())
}

/// The gallery serves from the app's own origin, so an image goes out only as the image its bytes are, never as the
/// content type a client declared: an image declared as HTML would run script there, as anyone who opens the link.
#[laravel::test]
async fn an_image_is_served_as_its_bytes_never_as_a_declared_html_type(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "A", "main", &[], &[("web/home", RED)]).await;
    let sha = visualci_core::sha256_hex(&png(RED));
    db::query!("UPDATE blobs SET content_type = 'text/html' WHERE sha256 = {sha}").update().await?;
    let home = app.get(format!("/g/{}/web/web/home.png", w.org.slug)).await;
    home.assert_ok();
    assert_eq!(header(&home, "content-type"), "image/png");
    assert_eq!(header(&home, "x-content-type-options"), "nosniff");
    assert_eq!(header(&home, "access-control-allow-origin"), "*");
    assert!(header(&home, "content-security-policy").contains("sandbox"));
    Ok(())
}

/// A project's gallery credits stop at the day's cap; a purge covers what dropped out of the gallery since the last
/// one; and a purge that used up its tries is counted in `/status`.
#[laravel::test]
async fn credits_stop_at_the_cap_and_purges_cover_what_dropped_out(app: Application) -> laravel::Result<()> {
    Box::pin(cap_and_dropouts(app)).await
}

async fn cap_and_dropouts(app: Application) -> laravel::Result<()> {
    use app::jobs::purge_gallery::PurgeGallery;
    let w = world().await?;
    w.build(&app, "A", "main", &[], &[("web/home", RED), ("web/about", GREEN)]).await;
    let project = Project::find_or_fail(w.project.id).await?;

    for _ in 0..3 {
        assert!(app::domain::credits::spend_gallery(&project, 1, 3).await?);
    }
    assert!(!app::domain::credits::spend_gallery(&project, 1, 3).await?, "past the cap: served free");
    assert_eq!(w.gallery_credits().await, (1, 3));

    // The first purge records what's published: both manifest URLs, and two screenshots with their thumbnails' URLs.
    let first = PurgeGallery { build_id: None, project_id: Some(project.id), urls: vec![] }.plan().await?;
    assert_eq!(first.current.len(), 6, "{:?}", first.current);
    let (id, current) = (project.id, json!(first.current));
    db::query!("UPDATE projects SET gallery_urls = {current} WHERE id = {id}").update().await?;

    // about.png leaves the gallery (removed, and the removal approved): the next purge includes it.
    let b = w.build(&app, "B", "main", &["A"], &[("web/home", RED)]).await;
    let b = w.review(b, "approve").await;
    let plan = PurgeGallery { build_id: Some(b.id), project_id: None, urls: vec![] }.plan().await?;
    let about = format!("https://app.visualci.test/g/{}/web/web/about.png", w.org.slug);
    assert!(plan.urls.contains(&about), "{:?}", plan.urls);
    assert!(!plan.current.contains(&about), "{:?}", plan.current);

    // A purge that used up its tries.
    PurgeGallery { build_id: Some(b.id), project_id: None, urls: vec![about] }
        .record_failure("Cloudflare purge: HTTP 500")
        .await?;
    assert_eq!(app.get("/status").await.json()["gallery_purges_failed"], 1);
    Ok(())
}

/// Every way to make a project goes through one create path, which starts its gallery off: a visualci.yml that names a
/// gallery publishes nothing until someone turns the gallery on, and the build's warnings say why (case studies, 7).
#[laravel::test]
async fn a_new_project_publishes_nothing_until_its_gallery_is_turned_on(app: Application) -> laravel::Result<()> {
    let mut w = world().await?;
    let project = app::domain::projects::create(w.org.id, "fresh", "Fresh").await?.expect("a valid, free slug");
    assert!(!project.gallery_enabled, "a new project's gallery starts off");
    let (old, new) = (w.project.id, project.id);
    db::query!("UPDATE project_tokens SET project_id = {new} WHERE project_id = {old}").update().await?;
    w.project = project;

    let b = w.build(&app, "A", "main", &[], &[("web/home", RED)]).await;
    let base = format!("/g/{}/fresh", w.org.slug);
    app.get(format!("{base}.json")).await.assert_status(404);
    app.get(format!("{base}/web/home.png")).await.assert_status(404);
    let project = Project::find_or_fail(new).await?;
    let warnings = app::domain::build_settings::warnings_of(&project, &b);
    assert_eq!(warnings, vec![app::domain::build_settings::GALLERY_OFF.to_string()]);

    // Turned on, it publishes, and the warning goes.
    let change = serde_json::from_value(json!({ "gallery_enabled": true })).expect("a settings change");
    let project = app::domain::projects::change_settings(project, None, change).await?.expect("a valid change");
    app.get(format!("{base}/web/home.png")).await.assert_ok();
    assert!(app::domain::build_settings::warnings_of(&project, &b).is_empty());
    Ok(())
}

#[laravel::test]
async fn screenshots_get_a_webp_thumbnail_that_follows_approvals(app: Application) -> laravel::Result<()> {
    Box::pin(thumbnails(app)).await
}

/// The thumbnails: one per published screenshot (not a 2x copy), 640 px wide for a wider one and at its own size for a
/// narrower one when that saves enough, listed in the manifest with every item's size, served at a stable URL that follows approvals, and deleted with the screenshot or the gallery.
async fn thumbnails(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let base = format!("/g/{}/web", w.org.slug);
    let files = |wide: [u8; 3]| {
        vec![
            ("web/wide", png_sized(1440, 999, wide)),
            ("web/wide-2x", png_sized(2880, 1998, wide)),
            ("web/narrow", png_sized(390, 844, GREEN)),
            ("web/phone", busy_png(390, 1500)),
            ("web/tall", png_sized(700, 18_000, GREEN)),
            ("private/big", png_sized(1440, 999, BLUE)),
        ]
    };
    w.build_files(&app, "A", "main", &[], &files(RED)).await;

    // Made when the default-branch build finished (the queue runs at once in tests), for the wide and narrow 1x shots.
    let thumbs = gallery::thumbs(w.project.id).await?;
    let made: Vec<_> = thumbs.values().flatten().collect();
    assert_eq!(made.len(), 3, "not the 2x copy, the small narrow shot or the unpublished one: {thumbs:?}");
    // The narrow one small enough as it is: a row saying none can be made, so no request tries again.
    assert_eq!(thumbs.len(), 4, "{thumbs:?}");
    assert_eq!(thumbs.values().filter(|t| t.is_none()).count(), 1);
    let manifest: Value = app.get(format!("{base}.json")).await.json().clone();
    let items = manifest["groups"][0]["items"].as_array().unwrap();
    let item = |name: &str| items.iter().find(|i| i["name"] == name).unwrap().clone();
    let (wide, narrow) = (item("web/wide"), item("web/narrow"));
    assert_eq!(wide["bytes"], png_sized(1440, 999, RED).len(), "{wide}");
    assert_eq!(narrow["bytes"], png_sized(390, 844, GREEN).len());
    assert!(narrow.get("thumb").is_none() && item("web/wide-2x").get("thumb").is_none(), "{manifest}");
    // The page too tall for a whole-page WebP gets one of its top, cropped to 1:4 (700 x 2,800, scaled to 640 wide).
    let tall = item("web/tall");
    assert_eq!((tall["thumb"]["width"].as_u64(), tall["thumb"]["height"].as_u64()), (Some(640), Some(2_560)), "{tall}");
    // A phone's full-page shot gets a WebP at its own size, much smaller than its PNG.
    let phone = item("web/phone");
    assert_eq!((phone["thumb"]["width"].as_i64(), phone["thumb"]["height"].as_i64()), (Some(390), Some(1500)));
    assert!(phone["thumb"]["bytes"].as_i64().unwrap() * 4 <= phone["bytes"].as_i64().unwrap() * 3, "{phone}");
    let thumb = &wide["thumb"];
    let thumb_url = thumb["url"].as_str().unwrap();
    let (thumb_path, thumb_version) = thumb_url.split_once("?v=").expect("a version");
    assert_eq!(thumb_path, format!("{}{base}/web/wide.thumb.webp", app::http::api::builds::app_url()), "{thumb}");
    assert_eq!((thumb["width"].as_i64(), thumb["height"].as_i64()), (Some(640), Some(444)));

    // Served as WebP, with its own ETag, for a credit like any image.
    let r = app.get(format!("{base}/web/wide.thumb.webp")).await;
    r.assert_ok();
    assert_eq!(header(&r, "content-type"), "image/webp");
    assert_eq!(header(&r, "cache-control"), "public, max-age=60, s-maxage=60");
    assert_eq!(header(&r, "content-length"), thumb["bytes"].to_string());
    let first = header(&r, "etag");
    // Its version is the thumbnail file's own
    assert_eq!(first.trim_matches('"')[..12], *thumb_version, "{thumb}");
    assert_eq!(w.gallery_credits().await, (1, 1));
    let stored = app::storage::BlobStore::current().await?.get(first.trim_matches('"')).await?;
    assert_eq!(image::guess_format(&stored).unwrap(), image::ImageFormat::WebP);
    let decoded = image::load_from_memory(&stored).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (640, 444));
    // None for a shot that doesn't get one, nor for an unpublished one.
    for path in ["web/narrow.thumb.webp", "web/wide-2x.thumb.webp", "private/big.thumb.webp", "web/wide.thumb.png"] {
        app.get(format!("{base}/{path}")).await.assert_status(404);
    }
    // The phone shot's is served the same way, as a WebP at its own size.
    let phone_etag = header(&app.get(format!("{base}/web/phone.thumb.webp")).await, "etag");
    let stored = app::storage::BlobStore::current().await?.get(phone_etag.trim_matches('"')).await?;
    assert_eq!(image::guess_format(&stored).unwrap(), image::ImageFormat::WebP);
    let decoded = image::load_from_memory(&stored).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (390, 1500));

    // A pending change keeps the old thumbnail; approving it makes the new one and deletes the old blob.
    let b = w.build_files(&app, "B", "main", &["A"], &files(PURPLE)).await;
    assert_eq!(header(&app.get(format!("{base}/web/wide.thumb.webp")).await, "etag"), first);
    let b = w.review(b, "approve").await;
    // As the API, the app and MCP do after a review.
    app::events::BuildChanged { build_id: b.id }.dispatch().await?;
    let now = header(&app.get(format!("{base}/web/wide.thumb.webp")).await, "etag");
    assert_ne!(now, first, "the thumbnail follows the approval");
    let old = first.trim_matches('"').to_string();
    assert!(app::models::Blob::find(old).await?.is_none(), "the old thumbnail's blob is deleted");
    // The approval's purge covers the thumbnail's URL too.
    let stale = gallery::stale_urls("https://app.visualci.com", &b).await?;
    assert!(stale.iter().any(|u| u.ends_with("/web/wide.thumb.webp")), "{stale:?}");

    // Retention keeps a thumbnail while its row does.
    let kept = now.trim_matches('"').to_string();
    let k = kept.clone();
    db::query!("UPDATE blobs SET created_at = now() - interval '200 days', updated_at = now() - interval '200 days' WHERE sha256 = {k}")
        .update()
        .await?;
    app::domain::retention::prune(None, 90, false).await?;
    assert!(app::models::Blob::find(kept.clone()).await?.is_some(), "retention leaves a thumbnail alone");

    // A screenshot that leaves the gallery (removed, and the removal approved) takes its thumbnail with it.
    let without: Vec<(&str, Vec<u8>)> = files(PURPLE).into_iter().filter(|(n, _)| *n != "web/wide").collect();
    let d = w.build_files(&app, "D", "main", &["B", "A"], &without).await;
    let d = w.review(d, "approve").await;
    app::events::BuildChanged { build_id: d.id }.dispatch().await?;
    assert_eq!(gallery::thumbs(w.project.id).await?.values().flatten().count(), 2, "the wide shot's is gone");
    assert!(app::models::Blob::find(kept.clone()).await?.is_none(), "its blob is deleted");
    app.get(format!("{base}/web/wide.thumb.webp")).await.assert_status(404);

    // Turned off, the gallery's thumbnails go with it.
    let project = Project::find_or_fail(w.project.id).await?;
    let change = serde_json::from_value(json!({ "gallery_enabled": false })).expect("a settings change");
    app::domain::projects::change_settings(project, None, change).await?.expect("a valid change");
    assert!(gallery::thumbs(w.project.id).await?.is_empty(), "the none-row goes too");
    Ok(())
}

#[laravel::test]
async fn a_long_thumbnail_sync_stops_at_its_budget_and_the_next_carries_on(app: Application) -> laravel::Result<()> {
    Box::pin(thumbnails_in_runs(app)).await
}

/// VISUALCI-PROD-SERVER-5: a gallery's first sync had 48 thumbnails to make and passed the job's 1-minute timeout.
/// A sync starts new thumbnails only until its budget has passed (always at least one), says when some are left, and
/// the next sync makes those without redoing the others; the job queues itself again until none are left.
async fn thumbnails_in_runs(app: Application) -> laravel::Result<()> {
    use app::domain::gallery_thumbs;

    let w = world().await?;
    let files = vec![
        ("web/a", png_sized(1440, 999, RED)),
        ("web/b", png_sized(1440, 999, GREEN)),
        ("web/c", png_sized(1440, 999, BLUE)),
    ];
    w.build_files(&app, "A", "main", &[], &files).await;
    let all = gallery::thumbs(w.project.id).await?;
    assert_eq!(all.values().flatten().count(), 3, "the build's sync made all three: {all:?}");

    let project_id = w.project.id;
    let forget = || async move {
        db::query!("DELETE FROM gallery_thumbnails WHERE project_id = {project_id}").delete().await.map(drop)
    };
    forget().await?;
    let project = Project::find_or_fail(w.project.id).await?;
    let mut runs = Vec::new();
    loop {
        let synced = gallery_thumbs::sync(&project, std::time::Duration::ZERO).await?;
        runs.push((synced.made, synced.more));
        assert!(runs.len() <= 3, "{runs:?}");
        if !synced.more {
            break;
        }
    }
    assert_eq!(runs, vec![(1, true), (1, true), (1, false)], "one at a time with no budget left, each run carrying on");
    assert_eq!(gallery::thumbs(w.project.id).await?, all, "the same thumbnails as one run makes");
    let again = gallery_thumbs::sync(&project, std::time::Duration::ZERO).await?;
    assert_eq!((again.made, again.more), (0, false), "nothing left to make");

    // The job carries on by itself.
    forget().await?;
    app::jobs::gallery_thumbs::SyncGalleryThumbs { project_id }.dispatch().await?;
    assert_eq!(gallery::thumbs(w.project.id).await?, all);
    Ok(())
}

/// A row saying none could be made, written under an older rule (one that made no thumbnail for a narrow shot, as the
/// release still serving does during a rollout), counts as not tried: the next sync tries again under the current one.
#[laravel::test]
async fn a_screenshot_an_older_rule_made_no_thumbnail_of_is_tried_again(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let (phone, small) = (busy_png(390, 1500), png_sized(390, 844, GREEN));
    w.build_files(&app, "A", "main", &[], &[("web/phone", phone.clone()), ("web/small", small.clone())]).await;
    let project_id = w.project.id;
    db::query!("DELETE FROM gallery_thumbnails WHERE project_id = {project_id}").delete().await?;
    for sha in [visualci_core::sha256_hex(&phone), visualci_core::sha256_hex(&small)] {
        db::query!("INSERT INTO gallery_thumbnails (project_id, source_sha256, rule) VALUES ({project_id}, {sha}, 1)")
            .insert()
            .await?;
    }
    assert!(gallery::thumbs(project_id).await?.is_empty(), "both count as not tried");

    use app::domain::gallery_thumbs;
    let project = Project::find_or_fail(project_id).await?;
    assert_eq!(gallery_thumbs::sync(&project, gallery_thumbs::BUDGET).await?.made, 1);
    let thumbs = gallery::thumbs(project_id).await?;
    assert_eq!(thumbs.len(), 2, "the small shot is recorded again, under this rule: {thumbs:?}");
    let made = thumbs[&visualci_core::sha256_hex(&phone)].as_ref().expect("the phone shot has one now");
    assert_eq!((made.width, made.height), (390, 1500));
    assert_eq!(gallery_thumbs::sync(&project, gallery_thumbs::BUDGET).await?.made, 0, "nothing left to try");
    Ok(())
}

#[laravel::test]
async fn a_gallery_can_publish_screenshots_pushed_from_a_laptop(app: Application) -> laravel::Result<()> {
    Box::pin(laptop_gallery(app)).await
}

/// sc-9568: a project whose screenshots come from a laptop (`visualci publish --environment laptop`) names that
/// environment in visualci.yml; its gallery publishes only that environment's approved default-branch screenshots.
async fn laptop_gallery(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let base = format!("/g/{}/web", w.org.slug);
    // `visualci publish` sends a suite of its own, `gallery`.
    let laptop = |commit: &'static str, parents: &'static [&'static str]| Built {
        name: "gallery",
        commit,
        branch: "main",
        parents,
        environment: "laptop",
        gallery: Some("laptop"),
    };
    let files = |rgb: [u8; 3]| vec![("web/home", png(rgb))];

    // CI's screenshots aren't the laptop gallery's: nothing published from them.
    let ci = Built {
        name: "default",
        commit: "A",
        branch: "main",
        parents: &[],
        environment: "ci",
        gallery: Some("laptop"),
    };
    Box::pin(w.build_inner(&app, ci, &files(RED))).await;
    app.get(format!("{base}/web/home.png")).await.assert_status(404);

    // The laptop's first push on the default branch: its own environment's first build.
    let b = Box::pin(w.build_inner(&app, laptop("B", &["A"]), &files(GREEN))).await;
    if b.review_state == "pending" {
        w.review(b, "approve").await;
    }
    let home = app.get(format!("{base}/web/home.png")).await;
    home.assert_ok();
    assert_eq!(header(&home, "etag"), etag(GREEN));

    // A later push waits for review like any build; approved, the gallery serves it.
    let c = Box::pin(w.build_inner(&app, laptop("C", &["B", "A"]), &files(BLUE))).await;
    assert_eq!(c.review_state, "pending", "a change waits for review");
    assert_eq!(header(&app.get(format!("{base}/web/home.png")).await, "etag"), etag(GREEN));
    w.review(c, "approve").await;
    assert_eq!(header(&app.get(format!("{base}/web/home.png")).await, "etag"), etag(BLUE));

    // CI's suite keeps its own baselines, and a CI build whose visualci.yml names no gallery environment publishes
    // `ci`'s approved screenshot (the first build's) again, not the laptop's.
    let d = Built {
        name: "default",
        commit: "D",
        branch: "main",
        parents: &["C", "B", "A"],
        environment: "ci",
        gallery: None,
    };
    let d = Box::pin(w.build_inner(&app, d, &files(PURPLE))).await;
    assert_eq!(d.review_state, "pending", "CI's own suite still compares with CI's approved screenshot");
    assert_eq!(header(&app.get(format!("{base}/web/home.png")).await, "etag"), etag(RED));
    let m: Value = app.get(format!("{base}.json")).await.json().clone();
    assert_eq!(m["groups"][0]["items"].as_array().map(Vec::len), Some(1), "one item per screenshot: {m}");

    // A laptop's local runs can't feed the gallery's environment: a local build uses `local` or `local-*`.
    let refused = app
        .post("/api/v1/builds")
        .header("authorization", format!("Bearer {}", w.token))
        .json(json!({ "commit": "E", "branch": "main", "mode": "local", "environment": "laptop" }))
        .await;
    refused.assert_status(400);
    assert!(refused.text().contains("local builds use local or local-<name>"), "{}", refused.text());
    Ok(())
}

/// After the organization's slug changes, its old gallery URLs redirect to the new ones for good, so pages that embed
/// them keep working.
#[laravel::test]
async fn a_renamed_organizations_old_gallery_urls_redirect(app: Application) -> laravel::Result<()> {
    Box::pin(renamed_gallery(app)).await
}

async fn renamed_gallery(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "A", "main", &[], &[("web/home", RED)]).await;
    let (old, new) = (w.org.slug.clone(), format!("{}-hq", w.org.slug));
    app::auth::orgs::rename(w.org.id, &new).await?;

    let m = app.get(format!("/g/{old}/web.json")).await;
    m.assert_status(301);
    assert!(header(&m, "location").ends_with(&format!("/g/{new}/web.json")), "{}", header(&m, "location"));
    assert_eq!(header(&m, "access-control-allow-origin"), "*");
    let m = app.get(format!("/g/{old}/web/gallery.json")).await;
    m.assert_status(301);
    assert!(header(&m, "location").ends_with(&format!("/g/{new}/web/gallery.json")), "{}", header(&m, "location"));
    let i = app.get(format!("/g/{old}/web/web/home.png")).await;
    i.assert_status(301);
    assert!(header(&i, "location").ends_with(&format!("/g/{new}/web/web/home.png")), "{}", header(&i, "location"));

    let m = app.get(format!("/g/{new}/web.json")).await;
    m.assert_ok();
    assert_eq!(m.json()["project"], format!("{new}/web"));
    app.get(format!("/g/{new}/web/web/home.png")).await.assert_ok();
    // An organization that never had the slug: still a 404
    app.get("/g/nobody-had-this/web.json").await.assert_status(404);
    // A project with no public gallery under the old slug: a 404 too, never a redirect
    app.get(format!("/g/{old}/nothing.json")).await.assert_status(404);
    app.get(format!("/g/{old}/nothing/web/home.png")).await.assert_status(404);
    Ok(())
}

#[laravel::test]
async fn a_reported_version_keeps_what_the_gallery_published_at_its_commit(app: Application) -> laravel::Result<()> {
    Box::pin(versions(app)).await
}

/// sc-9563: `POST /api/v1/versions` freezes what the gallery published at a commit; the version is served at its own
/// URLs as it was, whatever the gallery publishes later, and every manifest lists the versions.
async fn versions(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let auth = format!("Bearer {}", w.token);
    let base = format!("/g/{}/web", w.org.slug);
    let wide = |rgb| png_sized(1000, 500, rgb);
    w.build_files(&app, "A", "main", &[], &[("web/home", wide(RED)), ("web/about", png(GREEN))]).await;
    let release = |version: &str, commit: &str, parents: &[&str]| {
        let body = json!({ "version": version, "commit": commit, "parent_commits": parents });
        let auth = auth.clone();
        let app = &app;
        async move { app.post("/api/v1/versions").header("authorization", &auth).json(body).await }
    };

    // No version yet: the manifest has no versions list.
    assert!(app.get(format!("{base}.json")).await.json().get("versions").is_none());

    // v1.0.0 at A.
    let v1 = release("v1.0.0", "A", &[]).await;
    v1.assert_status(201);
    assert_eq!(v1.json()["key"], "v1-0-0");
    let at = format!("{}/g/{}/web", app::http::api::builds::app_url(), w.org.slug);
    assert_eq!(v1.json()["manifest"], format!("{at}/gallery@v1-0-0.json"));
    release("v1.0.0", "A", &[]).await.assert_status(200);
    let taken = release("v1.0.0", "B", &["A"]).await;
    taken.assert_status(409);
    assert!(taken.text().contains("already recorded at commit A"), "{}", taken.text());
    release("latest", "A", &[]).await.assert_status(400);
    release("v 2", "A", &[]).await.assert_status(400);
    release("v0.1", "Z", &[]).await.assert_status(422);

    // The gallery moves on: B changes home, approved.
    let b = w.build_files(&app, "B", "main", &["A"], &[("web/home", wide(BLUE)), ("web/about", png(GREEN))]).await;
    w.review(b, "approve").await;
    assert_eq!(header(&app.get(format!("{base}/web/home.png")).await, "etag"), etag_of(&wide(BLUE)));

    // v1.0.0 still serves what it froze, cached for good, and its thumbnail once made.
    let m = app.get(format!("{base}@v1-0-0.json")).await;
    m.assert_ok();
    assert_eq!(app.get(format!("{base}/gallery@v1-0-0.json")).await.text(), m.text(), "at both URLs");
    app.get(format!("{base}/gallery@v9.json")).await.assert_status(404);
    app.get(format!("{base}@v1-0-0/gallery.json")).await.assert_status(404);
    let manifest: Value = m.json().clone();
    assert_eq!(manifest["project"], format!("{}/web", w.org.slug));
    assert_eq!(manifest["version"]["label"], "v1.0.0");
    let home = manifest["groups"][0]["items"].as_array().unwrap().iter().find(|i| i["name"] == "web/home").unwrap();
    assert_eq!(home["url"], format!("{at}@v1-0-0/web/home.png?v={}", &etag_of(&wide(RED)).trim_matches('"')[..12]));
    assert_eq!(home["color"], "#ff0000", "the frozen picture's, not today's: {home}");
    let old = app.get(format!("{base}@v1-0-0/web/home.png")).await;
    old.assert_ok();
    assert_eq!(header(&old, "etag"), etag_of(&wide(RED)));
    assert_eq!(header(&old, "cache-control"), "public, max-age=31536000, immutable");
    app.get(format!("{base}@v9/web/home.png")).await.assert_status(404);
    app.get(format!("{base}@v1-0-0/web/nope.png")).await.assert_status(404);
    // Thumbnails are made in the background (the sync queue runs at once in tests): the version's is filled in.
    app::domain::gallery_thumbs::sync(&w.project, app::domain::gallery_thumbs::BUDGET).await?;
    let manifest: Value = app.get(format!("{base}@v1-0-0.json")).await.json().clone();
    let home = manifest["groups"][0]["items"].as_array().unwrap().iter().find(|i| i["name"] == "web/home").unwrap();
    assert_eq!(home["thumb"]["width"], 640, "{manifest}");
    let thumb = app.get(format!("{base}@v1-0-0/web/home.thumb.webp")).await;
    thumb.assert_ok();
    assert_eq!(header(&thumb, "content-type"), "image/webp");

    // v2.0.0 at B: newest first in every manifest.
    release("v2.0.0", "B", &["A"]).await.assert_status(201);
    for path in [format!("{base}.json"), format!("{base}@v1-0-0.json"), format!("{base}/gallery.json")] {
        let m: Value = app.get(&path).await.json().clone();
        let keys: Vec<&str> = m["versions"].as_array().unwrap().iter().map(|v| v["key"].as_str().unwrap()).collect();
        assert_eq!(keys, ["v2-0-0", "v1-0-0"], "{path}: {m}");
        assert_eq!(m["versions"][1]["manifest"], format!("{at}/gallery@v1-0-0.json"), "{path}");
    }
    let listed: Value = app.get("/api/v1/versions").header("authorization", &auth).await.json().clone();
    assert_eq!(listed["versions"][0]["label"], "v2.0.0");

    // A version recorded after main moved on keeps what was approved at its commit. C changes home and waits for
    // review; D, after it, is approved (approving home's change). v3.0.0, recorded at C afterwards, still has B's home.
    w.build_files(&app, "C", "main", &["B"], &[("web/home", wide(PURPLE)), ("web/about", png(GREEN))]).await;
    let d = w.build_files(&app, "D", "main", &["C"], &[("web/home", wide(PURPLE)), ("web/about", png(GREEN))]).await;
    w.review(d, "approve").await;
    assert_eq!(header(&app.get(format!("{base}/web/home.png")).await, "etag"), etag_of(&wide(PURPLE)));
    release("v3.0.0", "C", &["B", "A"]).await.assert_status(201);
    let at_c = app.get(format!("{base}@v3-0-0/web/home.png")).await;
    at_c.assert_ok();
    assert_eq!(header(&at_c, "etag"), etag_of(&wide(BLUE)));

    // At most 500 versions a project: the next is refused, naming the limit; one already recorded still answers.
    let project_id = w.project.id;
    db::query!(
        "INSERT INTO gallery_versions (project_id, key, label, commit_sha, released_at, groups) \
         SELECT {project_id}, 'filler-' || n, 'filler-' || n, 'A', now() - interval '1 year', '[]' \
         FROM generate_series(1, 497) AS n"
    )
    .update()
    .await?;
    let full = release("v4.0.0", "D", &["C", "B", "A"]).await;
    full.assert_status(422);
    assert!(
        full.text().contains("the most a project keeps (500)") && full.text().contains("support"),
        "{}",
        full.text()
    );
    release("v1.0.0", "A", &[]).await.assert_status(200);

    // Retention keeps a version's screenshots, however old: v1's red home is in no kept build's baselines now.
    let red = visualci_core::sha256_hex(&wide(RED));
    db::query!("UPDATE blobs SET created_at = now() - interval '400 days', updated_at = now() - interval '400 days' WHERE sha256 = {red}")
        .update()
        .await?;
    app::domain::retention::prune(None, 30, false).await?;
    app.get(format!("{base}@v1-0-0/web/home.png")).await.assert_ok();
    Ok(())
}

fn etag_of(bytes: &[u8]) -> String {
    format!("\"{}\"", visualci_core::sha256_hex(bytes))
}

#[laravel::test]
async fn a_public_projects_manifest_links_each_item_to_its_snapshot_a_private_ones_to_nothing(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(snapshot_links(app)).await
}

/// The pid of a build's snapshot.
async fn snapshot_pid(build: &Build, name: &str) -> laravel::Result<laravel::str::Uuid> {
    let id = build.id;
    let rows = db::query!("SELECT pid FROM snapshots WHERE build_id = {id} AND name = {name}").select().await?;
    rows[0].try_get("pid")
}

async fn snapshot_links(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let base = format!("/g/{}/web", w.org.slug);
    let a = w.build(&app, "A", "main", &[], &[("web/home", RED), ("web/about", GREEN)]).await;
    let b = w.build(&app, "B", "main", &["A"], &[("web/home", BLUE), ("web/about", GREEN)]).await;
    let b = w.review(b, "approve").await;
    let links = |m: &Value| -> Vec<(String, Option<String>)> {
        m["groups"][0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| (i["name"].as_str().unwrap().to_string(), i["snapshot"].as_str().map(str::to_string)))
            .collect()
    };

    // Private (the default): no link, and nothing else about builds, not even a number.
    let m = app.get(format!("{base}.json")).await;
    m.assert_ok();
    let manifest: Value = m.json().clone();
    assert!(links(&manifest).iter().all(|(_, s)| s.is_none()), "{manifest}");
    assert!(!m.text().contains("/builds/") && !m.text().contains("snapshot"), "{}", m.text());

    // Public: each item links to the snapshot that published its image, a page anyone can open.
    let id = w.project.id;
    db::query!("UPDATE projects SET public = true WHERE id = {id}").update().await?;
    let manifest: Value = app.get(format!("{base}.json")).await.json().clone();
    let org = &w.org.slug;
    let expect = [
        ("web/about", a.number, snapshot_pid(&a, "web/about").await?),
        ("web/home", b.number, snapshot_pid(&b, "web/home").await?),
    ];
    for (name, number, pid) in expect {
        let link = links(&manifest).into_iter().find(|(n, _)| n == name).and_then(|(_, s)| s);
        let link = link.unwrap_or_else(|| panic!("{name} has no snapshot link: {manifest}"));
        assert!(link.ends_with(&format!("/{org}/web/builds/{number}/snapshots/{pid}")), "{name}: {link}");
        app.get(format!("/api/ui/orgs/{org}/projects/web/builds/{number}/snapshots/{pid}")).await.assert_ok();
    }

    // An image changed back to bytes it had before is a change too: it came from the build that reverted it, never
    // from the earlier one with the same bytes. The image beside it, kept again, still came from the first build.
    let c = w.build(&app, "C", "main", &["B", "A"], &[("web/home", RED), ("web/about", GREEN)]).await;
    let c = w.review(c, "approve").await;
    let manifest: Value = app.get(format!("{base}.json")).await.json().clone();
    let expect = [
        ("web/about", a.number, snapshot_pid(&a, "web/about").await?),
        ("web/home", c.number, snapshot_pid(&c, "web/home").await?),
    ];
    for (name, number, pid) in expect {
        let link = links(&manifest).into_iter().find(|(n, _)| n == name).and_then(|(_, s)| s);
        let link = link.unwrap_or_else(|| panic!("{name} has no snapshot link: {manifest}"));
        assert!(link.ends_with(&format!("/{org}/web/builds/{number}/snapshots/{pid}")), "{name}: {link}");
    }

    // Private again: the links go, and so does the page.
    db::query!("UPDATE projects SET public = false WHERE id = {id}").update().await?;
    let m = app.get(format!("{base}.json")).await;
    assert!(!m.text().contains("/builds/") && !m.text().contains("snapshot"), "{}", m.text());
    let pid = snapshot_pid(&b, "web/home").await?;
    app.get(format!("/api/ui/orgs/{org}/projects/web/builds/{}/snapshots/{pid}", b.number)).await.assert_status(404);
    Ok(())
}

#[laravel::test]
async fn a_merged_pull_requests_image_links_to_its_change_and_dates_from_reaching_the_default_branch(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(merged_origin(app)).await
}

async fn merged_origin(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let id = w.project.id;
    db::query!("UPDATE projects SET public = true WHERE id = {id}").update().await?;
    w.build(&app, "A", "main", &[], &[("web/home", RED), ("web/about", GREEN)]).await;
    // A pull request changes home, is approved, and is squash-merged as S; main's build at S keeps it unchanged.
    let f = w.build(&app, "F", "feature", &["A"], &[("web/home", BLUE), ("web/about", GREEN)]).await;
    let f = w.review(f, "approve").await;
    app::domain::baselines::record_merge(id, "feature", "main", "S", Some("F")).await?;
    let m = w.build(&app, "S", "main", &["A"], &[("web/home", BLUE), ("web/about", GREEN)]).await;
    let (f_home, m_home) = (snapshot_pid(&f, "web/home").await?, snapshot_pid(&m, "web/home").await?);
    // A test runs in one transaction, where every row has the same time: the pull request's build was a week earlier.
    let fid = f.id;
    db::query!("UPDATE snapshots SET created_at = now() - interval '7 days' WHERE build_id = {fid}").update().await?;
    let m_at = db::query!("SELECT to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS') AS t FROM snapshots WHERE pid = {m_home}")
        .select()
        .await?[0]
        .try_get::<String>("t")?;

    let manifest: Value = app.get(format!("/g/{}/web.json", w.org.slug)).await.json().clone();
    let home = manifest["groups"][0]["items"].as_array().unwrap().iter().find(|i| i["name"] == "web/home").unwrap();
    let link = home["snapshot"].as_str().unwrap();
    assert!(link.ends_with(&format!("/builds/{}/snapshots/{f_home}", f.number)), "the change is shown there: {link}");
    assert!(home["since"].as_str().unwrap().starts_with(&m_at), "since it reached main, not the week before: {home}");
    Ok(())
}

/// A burst of requests on a cold cache (a page's dozen thumbnails at once) computes the gallery once: the first
/// computes, the rest wait for it and read its result, rather than each resolving every baseline at once (the web
/// pod's OOM of 9 Dec 2026).
#[laravel::test]
async fn a_burst_on_a_cold_cache_computes_the_gallery_once(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "A", "main", &[], &[("web/home", RED), ("web/about", GREEN)]).await;
    // Another default branch than any computed so far: none of the cache's entries fit.
    let mut project = Project::find_or_fail(w.project.id).await?;
    project.default_branch = format!("cold-{}", laravel::str::uuid7().simple());
    let burst = (0..12).map(|_| gallery::published_computing(&project));
    let answers = futures_util::future::try_join_all(burst).await?;
    assert_eq!(answers.iter().filter(|(_, computed)| *computed).count(), 1, "computed once for the burst");
    let paths = |p: &gallery::Published| p.items.iter().map(|i| i.path.clone()).collect::<Vec<_>>();
    assert!(answers.iter().all(|(p, _)| paths(p) == paths(&answers[0].0)), "every request read the same gallery");
    Ok(())
}

#[laravel::test]
async fn a_pull_requests_build_leaves_the_computed_gallery_as_it_is(app: Application) -> laravel::Result<()> {
    Box::pin(pull_request_builds(app)).await
}

/// The gallery is built from the default branch: a pull request's builds (several an hour on a busy project) don't
/// make it compute again, and a default-branch build does.
async fn pull_request_builds(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "A", "main", &[], &[("web/home", RED)]).await;
    let project = Project::find_or_fail(w.project.id).await?;
    let computed = || async { gallery::published_computing(&project).await.map(|(_, computed)| computed) };
    // Computed once, by this read or the build's own work (its thumbnails), and read from the cache after
    computed().await?;
    assert!(!computed().await?, "a second read computed again");
    w.build(&app, "B", "feature", &["A"], &[("web/home", GREEN)]).await;
    assert!(!computed().await?, "a pull request's build changed what the gallery depends on");
    let c = w.build(&app, "C", "main", &["A"], &[("web/home", RED), ("web/about", BLUE)]).await;
    w.review(c, "approve").await;
    // A default-branch build and its approval are new input: the gallery has the new screenshot
    let (published, _) = gallery::published_computing(&project).await?;
    assert_eq!(published.items.len(), 2, "the cached gallery outlived a default-branch build");
    Ok(())
}
