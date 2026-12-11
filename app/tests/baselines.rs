//! Nothing becomes a baseline unreviewed: only a suite's first build with nothing to compare against is approved on its
//! own (the default branch's, or a pull request's first on its branch), and a branch's approvals reach the default
//! branch only when its pull request merges (`baselines::record_merge`, at the merge commit). A build never takes another branch's approvals.

use app::domain::{baselines, inherited, reviews};
use app::models::{Build, Project};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

/// An 8x6 PNG of one colour, with `nonce` in a `tEXt` chunk: the same pixels in every test, but bytes (and so a blob
/// key) of this test's own. Tests in the one binary (tests/all.rs) run at once, and identical bytes everywhere had them
/// all writing and verifying the same `blobs/<sha256>` together.
fn png(rgb: [u8; 3], nonce: &str) -> Vec<u8> {
    let img = picture(rgb).unwrap_or_else(|| image::RgbImage::from_pixel(8, 6, image::Rgb(rgb)));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    let encoded = out.into_inner();
    // After the signature (8 bytes) and IHDR (25): a chunk is length, type, data, then the CRC-32 of type and data.
    let data = [b"tEXt".as_slice(), b"Comment\0", nonce.as_bytes()].concat();
    let mut chunk = u32::try_from(data.len() - 4).unwrap().to_be_bytes().to_vec();
    chunk.extend_from_slice(&data);
    chunk.extend_from_slice(&crc32(&data).to_be_bytes());
    [&encoded[..33], &chunk, &encoded[33..]].concat()
}

/// `[boxes, 0, 254]` is no colour but a 128x64 white page with boxes, one 16-pixel diff tile each, far enough apart
/// that each changes a region of its own: bit 1 a blue box top left, 2 a green one top right, 4 a yellow one top
/// middle, 8 a cyan one there instead, 16 a red one top left instead, 32 a purple one lower middle.
pub(crate) const fn boxes(bits: u8) -> [u8; 3] {
    [bits, 0, 254]
}

/// The same boxes under a grey line added at the top, which moves them 16 px down on a page 16 px taller.
pub(crate) const fn below_a_line(bits: u8) -> [u8; 3] {
    [bits, 1, 254]
}

/// Identical blue boxes at the same left edge: bit 1 at the top, bit 2 32 px below it.
pub(crate) const fn repeated(bits: u8) -> [u8; 3] {
    [bits, 2, 254]
}

/// A white 128x64 page with a 16 px grey box top left, `darker` levels under white: too small to be a faint area, so
/// a few levels darker is under a threshold.
pub(crate) const fn grey_box(darker: u8) -> [u8; 3] {
    [darker, 3, 254]
}

fn picture(rgb: [u8; 3]) -> Option<image::RgbImage> {
    if let [darker, 3, 254] = rgb {
        let mut img = image::RgbImage::from_pixel(128, 64, image::Rgb([255, 255, 255]));
        for (px, py) in (0..16).flat_map(|px| (0..16).map(move |py| (px, py))) {
            img.put_pixel(px, py, image::Rgb([255 - darker; 3]));
        }
        return Some(img);
    }
    if let [bits, 2, 254] = rgb {
        let mut img = image::RgbImage::from_pixel(128, 64, image::Rgb([255, 255, 255]));
        for (bit, y) in [(1u8, 0u32), (2, 32)] {
            if bits & bit != 0 {
                for (px, py) in (0..16).flat_map(|px| (y..y + 16).map(move |py| (px, py))) {
                    img.put_pixel(px, py, image::Rgb([0, 0, 255]));
                }
            }
        }
        return Some(img);
    }
    let (bits, top) = match rgb {
        [bits, 0, 254] => (bits, 0),
        [bits, 1, 254] => (bits, 16),
        _ => return None,
    };
    let mut img = image::RgbImage::from_pixel(128, 64 + top, image::Rgb([255, 255, 255]));
    for (px, py) in (0..128).flat_map(|px| (0..top).map(move |py| (px, py))) {
        img.put_pixel(px, py, image::Rgb([200, 200, 200]));
    }
    let boxes: [(u8, u32, u32, [u8; 3]); 6] = [
        (1, 0, 0, [0, 0, 255]),
        (2, 96, 0, [0, 160, 0]),
        (4, 48, 0, [255, 220, 0]),
        (8, 48, 0, [0, 220, 220]),
        (16, 0, 0, [255, 0, 0]),
        (32, 64, 32, [128, 0, 128]),
    ];
    for (bit, x, y, colour) in boxes {
        if bits & bit != 0 {
            for (px, py) in (x..x + 16).flat_map(|px| (y + top..y + top + 16).map(move |py| (px, py))) {
                img.put_pixel(px, py, image::Rgb(colour));
            }
        }
    }
    Some(img)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// PUT the bytes to a presigned upload URL as the CLI does (`fixtures::upload`); anything but a success fails the test.
async fn upload(url: &str, bytes: Vec<u8>) {
    let put = app::testing::fixtures::upload(url, "image/png", bytes).await;
    assert!(put.status().is_success(), "PUT {url}: HTTP {}", put.status());
}

mod carries;
mod merge_commits;
mod merges;
mod pr_changeset;
mod stale_merges;

pub(crate) const RED: [u8; 3] = [255, 0, 0];
pub(crate) const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// How [`World::checked`] proves a build's content.
#[derive(PartialEq, Eq)]
enum Proof {
    /// The whole manifest's hash, on a full build.
    Manifest,
    /// Every group's hash, on a subset build.
    Groups,
}

pub(crate) struct World {
    pub(crate) project: Project,
    pub(crate) token: String,
    /// Makes this test's images' bytes its own ([`png`]).
    nonce: String,
}

pub(crate) async fn world() -> laravel::Result<World> {
    fixtures::blob_store().await?;
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "web").await?;
    assert_eq!(project.default_branch, "main");
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    // `approve` approves as the CI token (no person), whose approvals carry only while tokens may approve.
    db::query!("UPDATE projects SET tokens_can_approve = true WHERE id = {project_id}").update().await?;
    let nonce = laravel::str::uuid7().simple().to_string();
    Ok(World { project, token, nonce })
}

impl World {
    /// A finished CI build of these images on `branch` at `commit`, with these ancestor commits.
    pub(crate) async fn build(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
    ) -> Build {
        // Boxed: the test's own future would otherwise outgrow a test thread's stack.
        Box::pin(self.build_inner(app, commit, branch, None, parents, files, &[])).await
    }

    /// [`World::build_into`] with more fields for the build (`environment`, `config`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn build_with(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        base: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
        extra: serde_json::Value,
    ) -> Build {
        let id = Box::pin(self.start(app, commit, branch, Some((base, Some(1))), parents, files, extra)).await;
        Box::pin(self.finish(app, &id)).await
    }

    /// [`World::build`] for a pull request into `base`.
    pub(crate) async fn build_into(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        base: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
    ) -> Build {
        Box::pin(self.build_inner(app, commit, branch, Some((base, Some(1))), parents, files, &[])).await
    }

    /// [`World::build`] for a push (no pull request) that names a base branch anyway.
    async fn build_naming(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        base: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
    ) -> Build {
        Box::pin(self.build_inner(app, commit, branch, Some((base, None)), parents, files, &[])).await
    }

    /// [`World::build_into`] whose `missing` files are never uploaded, so they fail.
    async fn build_failing(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
        missing: &[&str],
    ) -> Build {
        Box::pin(self.build_inner(app, commit, branch, Some(("main", Some(1))), parents, files, missing)).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn build_inner(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        // The base branch it names, and its pull request.
        base: Option<(&str, Option<i32>)>,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
        // Files registered but never uploaded.
        missing: &[&str],
    ) -> Build {
        let auth = format!("Bearer {}", self.token);
        let mut body = json!({ "commit": commit, "branch": branch, "parent_commits": parents });
        if let Some((base, pr)) = base {
            body["base_branch"] = json!(base);
            if let Some(pr) = pr {
                body["pr_number"] = json!(pr);
            }
        }
        let created = app.post("/api/v1/builds").header("authorization", &auth).json(body).await;
        created.assert_ok();
        let id = created.json()["id"].as_str().unwrap().to_string();
        Box::pin(self.send(app, &id, files, missing)).await
    }

    /// Send these images to a build that's receiving (by its API id), and finalize it.
    async fn send(&self, app: &Application, id: &str, files: &[(&str, [u8; 3])], missing: &[&str]) -> Build {
        let auth = format!("Bearer {}", self.token);
        Box::pin(self.upload_all(app, id, files, missing)).await;
        let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
        assert_eq!(done.json()["state"], "completed", "{}", done.text());
        let pid: laravel::str::Uuid = id.parse().unwrap();
        Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
    }

    /// A subset CI build that sends nothing: CI skipped every job, their inputs unchanged since they last ran.
    pub(crate) async fn skipped(&self, app: &Application, commit: &str, branch: &str, parents: &[&str]) -> Build {
        Box::pin(self.skipped_suite(app, "default", commit, branch, parents)).await
    }

    /// [`World::skipped`] for the suite named `suite`.
    async fn skipped_suite(
        &self,
        app: &Application,
        suite: &str,
        commit: &str,
        branch: &str,
        parents: &[&str],
    ) -> Build {
        Box::pin(self.skipped_until(app, suite, commit, branch, parents, "completed")).await
    }

    /// [`World::skipped_suite`], finalized into `state` (`processing` while it waits for a merged pull request's build).
    async fn skipped_until(
        &self,
        app: &Application,
        suite: &str,
        commit: &str,
        branch: &str,
        parents: &[&str],
        state: &str,
    ) -> Build {
        let auth = format!("Bearer {}", self.token);
        let body =
            json!({ "commit": commit, "branch": branch, "parent_commits": parents, "subset": true, "name": suite });
        let created = app.post("/api/v1/builds").header("authorization", &auth).json(body).await;
        created.assert_ok();
        let id = created.json()["id"].as_str().unwrap().to_string();
        let done = app
            .post(format!("/api/v1/builds/{id}/finalize"))
            .header("authorization", &auth)
            .json(json!({ "empty_reason": "inputs unchanged" }))
            .await;
        assert_eq!(done.json()["state"], state, "{}", done.text());
        let pid: laravel::str::Uuid = id.parse().unwrap();
        Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
    }

    /// A CI build that sends no files but proves what it holds for these images, as the CLI checks them before
    /// uploading (`/groups`): a full build by its manifest hash, or a subset build by its groups' hashes.
    async fn checked(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
        proof: Proof,
    ) -> Build {
        let subset = proof == Proof::Groups;
        let auth = format!("Bearer {}", self.token);
        let body = json!({ "commit": commit, "branch": branch, "parent_commits": parents, "subset": subset });
        let created = app.post("/api/v1/builds").header("authorization", &auth).json(body).await;
        created.assert_ok();
        let id = created.json()["id"].as_str().unwrap().to_string();
        let ignore = serde_json::to_value(visualci_core::snapshot_text::IgnoreRules::default()).unwrap();
        let entries: Vec<visualci_core::manifest::Entry> = files
            .iter()
            .map(|(name, rgb)| visualci_core::manifest::Entry {
                name: (*name).to_string(),
                platform: String::new(),
                kind: "image".into(),
                fingerprint: visualci_core::image_hash::fingerprint_bytes(&png(*rgb, &self.nonce)).unwrap(),
                format: None,
                engine: None,
                threshold: None,
                ignore_anti_aliasing: None,
                ignore: ignore.clone(),
            })
            .collect();
        let check = if proof == Proof::Manifest {
            json!({ "manifest_hash": visualci_core::manifest::manifest_hash(&entries) })
        } else {
            let groups: Vec<serde_json::Value> = visualci_core::manifest::groups(&entries, Default::default())
                .into_iter()
                .map(|g| json!({ "key": g.key, "hash": g.hash, "count": g.count }))
                .collect();
            json!({ "groups": groups })
        };
        let checked = app.post(format!("/api/v1/builds/{id}/groups")).header("authorization", &auth).json(check).await;
        checked.assert_ok();
        assert_eq!(checked.json()["changed"], json!([]), "the client proved every group unchanged: {}", checked.text());
        let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
        assert_eq!(done.json()["state"], "completed", "{}", done.text());
        let pid: laravel::str::Uuid = id.parse().unwrap();
        Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
    }

    /// A pull request build into main, created and not finalized: still receiving. Its API id, for [`World::send`].
    async fn receiving(&self, app: &Application, commit: &str, branch: &str, parents: &[&str]) -> String {
        let auth = format!("Bearer {}", self.token);
        let body = json!({ "commit": commit, "branch": branch, "parent_commits": parents, "base_branch": "main",
                           "pr_number": 1 });
        let created = app.post("/api/v1/builds").header("authorization", &auth).json(body).await;
        created.assert_ok();
        created.json()["id"].as_str().unwrap().to_string()
    }

    /// A jest suite's build as DocSpring's CI sends it: text snapshots split out of Jest `.snap` files
    /// (`visualci upload --from jest`), into a subset build named "jest". For a pull request into `base`.
    async fn jest(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        base: Option<&str>,
        parents: &[&str],
        files: &[(&str, &str)],
    ) -> Build {
        let mut body =
            json!({ "commit": commit, "branch": branch, "parent_commits": parents, "subset": true, "name": "jest" });
        if let Some(base) = base {
            body["base_branch"] = json!(base);
            body["pr_number"] = json!(7);
        }
        Box::pin(self.texts(app, body, files)).await
    }

    /// A build of these text snapshots, created with `body` (`POST /api/v1/builds`), sent and finalized.
    pub(crate) async fn texts(&self, app: &Application, body: serde_json::Value, files: &[(&str, &str)]) -> Build {
        let auth = format!("Bearer {}", self.token);
        let created = app.post("/api/v1/builds").header("authorization", &auth).json(body).await;
        created.assert_ok();
        let id = created.json()["id"].as_str().unwrap().to_string();
        let mut list = Vec::new();
        let mut bodies = Vec::new();
        for (name, text) in files {
            // The test's own bytes, as with images ([`png`]).
            let bytes = format!("{text}\n// {}\n", self.nonce).into_bytes();
            let sha = visualci_core::sha256_hex(&bytes);
            list.push(json!({
                "name": name, "platform": "", "kind": "text", "sha256": sha, "fingerprint": sha, "size": bytes.len(),
                "content_type": "text/plain",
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
                upload(url, bytes).await;
            }
        }
        let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
        assert_eq!(done.json()["state"], "completed", "{}", done.text());
        let pid: laravel::str::Uuid = id.parse().unwrap();
        Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
    }

    /// Register these images with a receiving build and upload them, all but the `missing` ones.
    async fn upload_all(&self, app: &Application, id: &str, files: &[(&str, [u8; 3])], missing: &[&str]) {
        if files.is_empty() {
            return;
        }
        let auth = format!("Bearer {}", self.token);
        let mut list = Vec::new();
        let mut bodies = Vec::new();
        for (name, rgb) in files {
            let bytes = png(*rgb, &self.nonce);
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
            if missing.iter().any(|m| s["name"] == *m) {
                continue;
            }
            if let Some(url) = s["upload_url"].as_str() {
                upload(url, bytes).await;
            }
        }
    }

    /// Create a build (with more fields from `extra`) and send its files, without finalizing it: its id.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        base: Option<(&str, Option<i32>)>,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
        extra: serde_json::Value,
    ) -> String {
        let auth = format!("Bearer {}", self.token);
        let mut body = json!({ "commit": commit, "branch": branch, "parent_commits": parents });
        for (k, v) in extra.as_object().into_iter().flatten() {
            body[k] = v.clone();
        }
        if let Some((base, pr)) = base {
            body["base_branch"] = json!(base);
            if let Some(pr) = pr {
                body["pr_number"] = json!(pr);
            }
        }
        let created = app.post("/api/v1/builds").header("authorization", &auth).json(body).await;
        created.assert_ok();
        let id = created.json()["id"].as_str().unwrap().to_string();
        Box::pin(self.upload_all(app, &id, files, &[])).await;
        id
    }

    /// Finalize a build [`World::start`] made, and wait for it to complete.
    pub(crate) async fn finish(&self, app: &Application, id: &str) -> Build {
        let auth = format!("Bearer {}", self.token);
        let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
        assert_eq!(done.json()["state"], "completed", "{}", done.text());
        let pid: laravel::str::Uuid = id.parse().unwrap();
        Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
    }

    async fn approve(&self, build: Build) -> Build {
        Box::pin(reviews::review(build, None, &reviews::Via::default(), "approve", None, None)).await.unwrap().unwrap()
    }
}

/// Each snapshot's state in a build, by name.
pub(crate) async fn states(build: &Build) -> laravel::Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> =
        app::domain::snapshots::of_build(build.id).await?.into_iter().map(|s| (s.name, s.state)).collect();
    out.sort();
    Ok(out)
}

/// A build's snapshot by name (its own row, or one it reads from an earlier build).
async fn row(build: &Build, name: &str) -> app::models::Snapshot {
    app::domain::snapshots::of_build(build.id).await.unwrap().into_iter().find(|s| s.name == name).unwrap()
}

fn warnings(build: &Build) -> Vec<String> {
    serde_json::from_value(build.warnings.clone()).unwrap_or_default()
}

/// How many baseline rows a build recorded.
async fn recorded(build: &Build) -> laravel::Result<i64> {
    let id = build.id;
    Ok(db::query!("SELECT COUNT(*) FROM baselines WHERE build_id = {id}").scalar().await?.unwrap_or_default())
}

/// A pull request's first build when nothing has a build yet (antvis/l7's, into a branch with no builds, waited on a
/// review of 18 new snapshots, 11 Dec 2026): nothing to compare, so it passes, and what it sent becomes the base
/// branch's baseline when it merges. Once there's something to compare with, a pull request's new snapshots wait.
#[laravel::test]
async fn a_pull_requests_first_build_with_nothing_to_compare_passes_and_its_merge_sets_the_baseline(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let first = w.build_into(&app, "p1", "feature", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!((first.conclusion.as_deref(), first.review_state.as_str()), (Some("changes"), "auto_approved"));
    assert_eq!(app::domain::builds::result(&first), "baseline");
    assert_eq!(recorded(&first).await?, 2);
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let check = app::forge::checks::check_for(&first, &w.project, &org).await?;
    assert_eq!(
        (check.conclusion.as_deref(), check.title.as_str()),
        (Some("success"), "First build: 2 new snapshots, nothing to compare")
    );
    // It merges: main's first build compares with what it sent
    baselines::record_merge(w.project.id, "feature", "main", "m1", Some("p1")).await?;
    let main = w.build(&app, "m1", "main", &["p1", "m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(main.conclusion.as_deref(), Some("unchanged"));
    // The next pull request's new snapshot has something to compare with: it waits for review
    let next = w
        .build_into(
            &app,
            "q1",
            "other",
            "main",
            &["m1", "p1", "m0"],
            &[("web/home", RED), ("web/about", RED), ("web/new", RED)],
        )
        .await;
    assert_eq!((next.conclusion.as_deref(), next.review_state.as_str()), (Some("changes"), "pending"));
    Ok(())
}

#[laravel::test]
async fn the_default_branchs_first_build_is_approved_and_becomes_the_baseline(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let first = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!((first.conclusion.as_deref(), first.review_state.as_str()), (Some("changes"), "auto_approved"));
    assert_eq!(recorded(&first).await?, 2);
    let next = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(next.conclusion.as_deref(), Some("unchanged"));
    Ok(())
}

#[laravel::test]
async fn a_build_never_takes_an_unrelated_branchs_approvals(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let feature = w.build(&app, "f1", "feature", &["f0"], &[("web/home", RED), ("web/about", RED)]).await;
    let feature = w.approve(feature).await;
    assert_eq!(feature.review_state, "approved");
    assert_eq!(recorded(&feature).await?, 2);

    // Another branch with no history in common: what `feature` approved isn't its baseline.
    let other = w.build(&app, "o1", "other", &["o0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(
        states(&other).await?,
        vec![("web/about".into(), "added".into()), ("web/home".into(), "added".into())],
        "added, not unchanged"
    );
    assert_eq!((other.conclusion.as_deref(), other.review_state.as_str()), (Some("changes"), "pending"));

    // Nor is it the default branch's before the pull request merges.
    let main = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(states(&main).await?, vec![("web/about".into(), "added".into()), ("web/home".into(), "added".into())]);
    Ok(())
}

#[laravel::test]
async fn a_squash_merged_pull_requests_approvals_reach_the_default_branch_at_the_merge(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(m1.review_state, "auto_approved");

    // The pull request changes the home page, and its change is approved.
    let f1 = w.build(&app, "f1", "feature", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(
        states(&f1).await?,
        vec![("web/about".into(), "unchanged".into()), ("web/home".into(), "changed".into())]
    );
    w.approve(f1).await;

    // Before the merge, main still compares with its own baseline.
    let before = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(
        states(&before).await?,
        vec![("web/about".into(), "unchanged".into()), ("web/home".into(), "changed".into())]
    );

    // Squash-merged as s1, a commit no feature build was on: the approvals move to main at s1.
    let moved = baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    assert_eq!(moved, 1);
    let after = w.build(&app, "m3", "main", &["s1", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(after.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&after).await?);
    Ok(())
}

/// sc-9247: a pull request into a release branch compares with what the release branch approved, not the default
/// branch's baseline, even with no ancestry in common that VisualCI can see (a shallow checkout sends none).
#[laravel::test]
async fn a_pull_request_into_a_release_branch_compares_with_the_release_branchs_approved_build(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(m1.review_state, "auto_approved");
    // release-1 moved on from main: its home page is green, approved there.
    let r1 = w.build(&app, "r1", "release-1", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    let r1 = w.approve(r1).await;
    assert_eq!(r1.review_state, "approved");
    // main moves on too, differently.
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    w.approve(m2).await;

    // The pull request into release-1 changes only the about page.
    let pr = w.build_into(&app, "f1", "fix", "release-1", &[], &[("web/home", GREEN), ("web/about", GREEN)]).await;
    assert_eq!(pr.base_build_id, Some(r1.id), "compared with release-1's approved build, not main's");
    assert_eq!(
        states(&pr).await?,
        vec![("web/about".into(), "changed".into()), ("web/home".into(), "unchanged".into())],
        "only the pull request's own change"
    );
    Ok(())
}

/// sc-9247 (the daisyUI case study): with nothing approved on the default branch, a re-run of a pull request's commit
/// compared with the pull request's own earlier, unapproved build, which hid what the pull request changes behind the
/// versions that build happened to be compared with. A base is only ever an approved build.
#[laravel::test]
async fn a_rerun_never_compares_with_its_own_unapproved_build(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(m1.review_state, "auto_approved");
    let first = w.build(&app, "p1", "feature", &[], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!((first.review_state.as_str(), first.base_build_id), ("pending", Some(m1.id)));

    // The project's default branch becomes one with no builds, and the job runs again on the same commit.
    let project_id = w.project.id;
    db::query!("UPDATE projects SET default_branch = 'master' WHERE id = {project_id}").update().await?;
    let again = w.build(&app, "p1", "feature", &[], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_ne!(again.base_build_id, Some(first.id), "never its own pending build");
    assert_eq!(again.base_build_id, None, "nothing approved to compare with");
    assert_eq!(
        states(&again).await?,
        vec![("web/about".into(), "added".into()), ("web/home".into(), "added".into())],
        "everything still waits for review: added, not compared with what the pending build was compared with"
    );
    assert_eq!(again.review_state, "pending");
    Ok(())
}

/// A pending build on the pull request's own branch is never the base: the next build on the branch compares with the
/// approved build underneath, and still shows the change nobody approved.
#[laravel::test]
async fn a_pending_build_on_the_branch_is_never_the_base(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let f1 =
        w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(f1.review_state, "pending");
    let f2 = w
        .build_into(&app, "f2", "feature", "main", &["f1", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)])
        .await;
    assert_eq!(f2.base_build_id, Some(m1.id), "the approved build, not the branch's pending one");
    assert_eq!(
        states(&f2).await?,
        vec![("web/about".into(), "unchanged".into()), ("web/home".into(), "changed".into())]
    );

    // Approving part of a pending build still counts for the branch's next build: the approval is a baseline row.
    let (name, f2_id) = ("web/home", f2.id);
    let home: i64 =
        db::query!("SELECT id FROM snapshots WHERE build_id = {f2_id} AND name = {name}").scalar().await?.unwrap();
    let all = app::domain::snapshots::of_build(f2.id).await?;
    let approved: Vec<&app::models::Snapshot> = all.iter().filter(|s| s.id == home).collect();
    baselines::record(&f2, &approved, None, None, "review").await?;
    let f3 = w
        .build_into(
            &app,
            "f3",
            "feature",
            "main",
            &["f2", "f1", "m1", "m0"],
            &[("web/home", GREEN), ("web/about", RED)],
        )
        .await;
    assert_eq!(f3.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&f3).await?);
    Ok(())
}

/// A pull request built on top of the default branch's unreviewed build compares with the approved build underneath,
/// and still says which of its changes are that build's own unreviewed ones.
#[laravel::test]
async fn a_pull_request_on_an_unreviewed_main_build_marks_the_inherited_changes(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(m2.review_state, "pending");
    let pr = w
        .build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", BLUE)])
        .await;
    assert_eq!(pr.base_build_id, Some(m1.id));
    assert_eq!(states(&pr).await?, vec![("web/about".into(), "changed".into()), ("web/home".into(), "changed".into())]);
    let found = inherited::of_build(&pr, &w.project).await?.expect("main's unreviewed change is marked");
    assert_eq!((found.build, found.snapshot_ids.len()), (m2.number, 1));
    Ok(())
}

/// A rerun of only the failed jobs leaves an empty build that follows the earlier build of its commit (sc-9044) and
/// shows its review state, approved included. It holds no snapshots, so it's never what a later build compares with:
/// that's the build it follows.
#[laravel::test]
async fn a_build_that_follows_another_is_never_the_base(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let f1 =
        w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    let f1 = w.approve(f1).await;
    let follower = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[]).await;
    assert_eq!((follower.covered_by_build_id, follower.review_state.as_str()), (Some(f1.id), "approved"));

    let f2 = w
        .build_into(&app, "f2", "feature", "main", &["f1", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)])
        .await;
    assert_eq!(f2.base_build_id, Some(f1.id), "the build it follows, not the empty follower");
    assert_eq!(f2.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&f2).await?);
    Ok(())
}

/// Review of #178: a pull request build approved in part before the default branch built its parent commit keeps
/// those approvals when its next build anchors on that later (higher-id) build: an approval is newer than the anchor
/// when its commit is nearer in the build's history, whatever its id.
#[laravel::test]
async fn a_partial_approval_survives_a_later_anchor_on_an_older_commit(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    // The pull request changes the home page and removes the about page.
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(states(&p1).await?, vec![("web/about".into(), "removed".into()), ("web/home".into(), "changed".into())]);
    // The reviewer approves only the removal (a removal has no image for an exact match to find).
    let all = app::domain::snapshots::of_build(p1.id).await?;
    let about: Vec<&app::models::Snapshot> = all.iter().filter(|s| s.name == "web/about").collect();
    baselines::record(&p1, &about, None, None, "review").await?;
    // main builds the pull request's parent commit afterwards, and it's approved (nothing changed).
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(m2.review_state, "auto_approved");
    assert!(m2.id > p1.id);

    let p2 = w.build_into(&app, "p2", "feature", "main", &["p1", "m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(p2.base_build_id, Some(m2.id));
    assert_eq!(
        states(&p2).await?,
        vec![("web/home".into(), "changed".into())],
        "the approved removal stays approved; the home page still waits"
    );
    Ok(())
}

/// Review of #178: a push build (no pull request) that names a base branch takes nothing from it: an unmerged branch's
/// approval mustn't pass a change on main.
#[laravel::test]
async fn a_push_build_naming_a_base_branch_takes_nothing_from_it(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let x = w.build(&app, "x1", "feature-x", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    w.approve(x).await;
    let m2 = w
        .build_naming(&app, "m2", "main", "feature-x", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)])
        .await;
    assert_eq!(m2.base_branch, None, "not stored without a pull request");
    assert_eq!(
        states(&m2).await?,
        vec![("web/about".into(), "unchanged".into()), ("web/home".into(), "changed".into())],
        "feature-x's approval doesn't pass main's change"
    );
    Ok(())
}

/// Review of #178: a pull request into release-1 takes the default branch's approvals only through its history, never
/// a newer main approval that release-1 doesn't have.
#[laravel::test]
async fn a_pull_request_into_a_release_branch_ignores_mains_newer_approvals(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let r1 = w.build(&app, "r1", "release-1", &["m1", "m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(r1.review_state, "auto_approved");
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    w.approve(m2).await;

    let pr = w
        .build_into(&app, "f1", "fix", "release-1", &["r1", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)])
        .await;
    assert_eq!(pr.base_build_id, Some(r1.id));
    assert_eq!(
        states(&pr).await?,
        vec![("web/about".into(), "unchanged".into()), ("web/home".into(), "changed".into())],
        "main approved green at a commit release-1 doesn't have: still a change for release-1"
    );
    Ok(())
}

/// Review of #178: from a pull request's second build on, its own earlier build is nearer in its history than the
/// base branch's unreviewed build; the inherited changes are still found on the base branch itself.
#[laravel::test]
async fn inherited_changes_are_found_from_the_pull_requests_second_build_on(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(m2.review_state, "pending");
    w.build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", BLUE)]).await;
    let f2 = w
        .build_into(
            &app,
            "f2",
            "feature",
            "main",
            &["f1", "m2", "m1", "m0"],
            &[("web/home", GREEN), ("web/about", BLUE)],
        )
        .await;
    assert_eq!(f2.base_build_id, Some(m1.id));
    let found = inherited::of_build(&f2, &w.project).await?.expect("main's unreviewed change is still marked");
    assert_eq!((found.build, found.snapshot_ids.len()), (m2.number, 1));
    Ok(())
}

/// Review of #178: a base branch with no builds at all (a wrong name, or one VisualCI never built) leaves the inherited
/// changes to the default branch, as the anchor falls back to it.
#[laravel::test]
async fn inherited_falls_back_to_the_default_branch_for_an_unbuilt_base(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    let pr = w
        .build_into(&app, "f1", "feature", "develop", &["m2", "m1", "m0"], &[("web/home", GREEN), ("web/about", BLUE)])
        .await;
    let found = inherited::of_build(&pr, &w.project).await?.expect("main's unreviewed change is marked");
    assert_eq!((found.build, found.snapshot_ids.len()), (m2.number, 1));
    Ok(())
}

/// A person to review as, with a name of this test's own.
pub(crate) async fn reviewer(w: &World) -> laravel::Result<app::models::User> {
    let (pid, email) = (laravel::str::uuid7(), format!("ada-{}@example.com", w.nonce));
    let user = laravel::model::create!(app::models::User { pid: pid, name: "Ada", email: email, staff: false }).await?;
    // With Write: an approval carries only while its approver may still approve (`approvers::still_approves`).
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    fixtures::member(&org, &user, "member").await?;
    Ok(user)
}

/// Approve or reject some of a build's snapshots (by name; all its changes when `names` is empty) as `user`.
pub(crate) async fn review_as(build: Build, user: Option<i64>, action: &str, names: &[&str]) -> laravel::Result<Build> {
    let ids = if names.is_empty() {
        None
    } else {
        Some(
            app::domain::snapshots::of_build(build.id)
                .await?
                .into_iter()
                .filter(|s| names.contains(&s.name.as_str()))
                .map(|s| s.id)
                .collect(),
        )
    };
    Ok(Box::pin(reviews::review(build, user, &reviews::Via::default(), action, ids, None)).await?.unwrap())
}

/// A build's snapshot by name.
pub(crate) async fn snapshot(build: &Build, name: &str) -> laravel::Result<app::models::Snapshot> {
    Ok(app::domain::snapshots::of_build(build.id).await?.into_iter().find(|s| s.name == name).unwrap())
}

#[test]
fn each_tests_images_have_the_same_pixels_and_bytes_of_their_own() {
    let (a, b) = (png(RED, "one"), png(RED, "two"));
    assert_ne!(visualci_core::sha256_hex(&a), visualci_core::sha256_hex(&b));
    let pixels = |bytes: &[u8]| image::load_from_memory(bytes).unwrap().to_rgb8().into_raw();
    assert_eq!(pixels(&a), pixels(&b));
    assert_eq!(
        visualci_core::image_hash::fingerprint_bytes(&a).unwrap(),
        visualci_core::image_hash::fingerprint_bytes(&b).unwrap()
    );
}
