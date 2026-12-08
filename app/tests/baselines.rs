//! Nothing becomes a baseline unreviewed: only the default branch's first build is approved on its own, a pull
//! request branch's first build waits for review, and a branch's approvals reach the default branch only when its pull
//! request merges (`baselines::record_merge`, at the merge commit). A build never takes another branch's approvals.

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
    let img = image::RgbImage::from_pixel(8, 6, image::Rgb(rgb));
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

/// PUT the bytes to a presigned upload URL as the CLI does (client.rs): a 429 or a 5xx from the store is tried again
/// with a jittered backoff (each retry printed); anything else that isn't a success fails the test with the store's
/// answer.
async fn upload(url: &str, bytes: Vec<u8>) {
    const TRIES: u32 = 6;
    for attempt in 1..=TRIES {
        let r = reqwest::Client::new()
            .put(url)
            .header("content-type", "image/png")
            .body(bytes.clone())
            .send()
            .await
            .unwrap();
        let status = r.status();
        if status.is_success() {
            return;
        }
        let body = r.text().await.unwrap_or_default();
        let retryable = status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
        assert!(retryable && attempt < TRIES, "PUT {url} (try {attempt}): HTTP {status}: {body}");
        eprintln!("PUT {url} (try {attempt}): HTTP {status}: {body}; trying again");
        // 0.5 s doubling, plus up to half again at random so tests that failed together don't retry together.
        let wait = 500u64 << (attempt - 1);
        let jitter = u64::from(laravel::str::uuid7().as_bytes()[15]) * wait / 2 / 255;
        tokio::time::sleep(std::time::Duration::from_millis(wait + jitter)).await;
    }
}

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
    token: String,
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
    async fn skipped(&self, app: &Application, commit: &str, branch: &str, parents: &[&str]) -> Build {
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
        let auth = format!("Bearer {}", self.token);
        let mut body =
            json!({ "commit": commit, "branch": branch, "parent_commits": parents, "subset": true, "name": "jest" });
        if let Some(base) = base {
            body["base_branch"] = json!(base);
            body["pr_number"] = json!(7);
        }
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
async fn states(build: &Build) -> laravel::Result<Vec<(String, String)>> {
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

#[laravel::test]
async fn a_pull_request_branchs_first_build_waits_for_review_and_records_no_baselines(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let first = w.build(&app, "f1", "feature", &["f0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(first.conclusion.as_deref(), Some("changes"));
    assert_eq!(first.review_state, "pending", "not auto_approved: nothing becomes a baseline unreviewed");
    assert_eq!(recorded(&first).await?, 0);
    assert_eq!(states(&first).await?, vec![("web/about".into(), "added".into()), ("web/home".into(), "added".into())]);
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

/// A pull request merged with changes nobody reviewed (its branch deleted, its build closed), and the base branch's CI
/// at the merge commit skipped the jobs, their inputs unchanged since they ran on the pull request (a subset build that
/// sends nothing). The base branch's build takes their snapshots from the pull request's newest build and compares them
/// with its own baseline, so the changes wait for a review there instead of the old baseline silently standing (DocSpring
/// PR #1326: build 159 came out unchanged while every later branch showed the three changes).
#[laravel::test]
async fn a_merge_commit_build_that_skipped_the_jobs_shows_the_pull_requests_unreviewed_changes(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(merged_unreviewed(app)).await
}

async fn merged_unreviewed(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let m1 = w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    assert_eq!(m1.review_state, "auto_approved");
    let f1 = w
        .build_into(
            &app,
            "f1",
            "feature",
            "main",
            &["m1", "m0"],
            &[("web/home", GREEN), ("web/about", RED), ("web/new", BLUE)],
        )
        .await;
    assert_eq!(f1.review_state, "pending");
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    app::domain::builds::close_branch(w.project.id, "feature", "the branch was deleted").await?;

    // main at the merge commit: CI ran none of the jobs, and says so.
    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![
            ("web/about".into(), "unchanged".into()),
            ("web/home".into(), "changed".into()),
            ("web/new".into(), "added".into())
        ]
    );
    assert_eq!(merged.review_state, "pending", "the changes wait for a review on main");
    let said = warnings(&merged);
    let expected = format!("2 snapshots this run didn't send are from build #{} of feature", f1.number);
    assert!(said.iter().any(|w| w.starts_with(&expected)), "{said:?}");
    let summary = app::domain::summary::summary_line(&merged).await?.unwrap_or_default();
    assert!(summary.contains(&format!("changes merged from feature (as of build #{})", f1.number)), "{summary}");

    // Approved there, the pull request's versions are main's baselines: a build that sends them is unchanged, and so
    // is the next skipped build.
    w.approve(merged).await;
    let full = w
        .build(&app, "m4", "main", &["s1", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED), ("web/new", BLUE)])
        .await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&full).await?);
    let next = w.skipped(&app, "m5", "main", &["m4", "s1", "m1", "m0"]).await;
    assert_eq!(next.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&next).await?);

    // Away from a merge commit, a skipped build carries the baseline forward unchanged, as before: another pull
    // request's unreviewed change, merged at another commit, isn't this build's.
    w.build_into(&app, "g1", "other", "main", &["m5", "m4"], &[("web/home", BLUE)]).await;
    baselines::record_merge(w.project.id, "other", "main", "s9", Some("g1")).await?;
    let other = w.skipped(&app, "m6", "main", &["m5", "m4"]).await;
    assert_eq!(other.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&other).await?);
    Ok(())
}

/// A snapshot the pull request never touched isn't its change, even when the base branch moved since the pull
/// request's build: another pull request merged first and its approved version is the baseline now. Carrying the
/// merged pull request's copy would show a revert of the other's approved change, and approving it would undo it.
/// The other pull request's own merge commit, skipped, takes its approved change as the baseline, with nothing to
/// review.
#[laravel::test]
async fn a_merge_carries_only_what_the_pull_request_changed_not_what_main_moved_since(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(untouched_snapshot(app)).await
}

async fn untouched_snapshot(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    // The feature changes the about page only.
    let f1 =
        w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/about", GREEN)]).await;
    assert_eq!(states(&f1).await?[1], ("web/home".into(), "unchanged".into()));
    // Another pull request changes the home page, is approved, and merges first at m2, skipped there.
    let o1 = w.build_into(&app, "o1", "other", "main", &["m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;
    w.approve(o1).await;
    baselines::record_merge(w.project.id, "other", "main", "m2", Some("o1")).await?;
    let m2 = w.skipped(&app, "m2", "main", &["m1", "m0"]).await;
    assert_eq!(m2.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&m2).await?);
    assert!(!warnings(&m2).iter().any(|w| w.contains("pull request merged")), "{:?}", warnings(&m2));

    // The feature merges without a rebase.
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    let merged = w.skipped(&app, "s1", "main", &["m2", "m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![("web/about".into(), "changed".into()), ("web/home".into(), "unchanged".into())]
    );
    Ok(())
}

/// A build at the merge commit that proved its content matches the baseline (its whole manifest, or every group, by
/// hash) holds the baseline: the merged pull request's unreviewed versions don't override it.
#[laravel::test]
async fn a_merge_commit_build_that_matched_its_baseline_keeps_it(app: Application) -> laravel::Result<()> {
    Box::pin(matched_merge(app)).await
}

async fn matched_merge(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let files = [("web/home", RED), ("web/about", RED)];
    w.build(&app, "m1", "main", &["m0"], &files).await;
    w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    // The whole manifest, on a full build.
    let whole = w.checked(&app, "s1", "main", &["m1", "m0"], &files, Proof::Manifest).await;
    assert_eq!(whole.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&whole).await?);
    assert!(!warnings(&whole).iter().any(|w| w.contains("pull request merged")), "{:?}", warnings(&whole));
    // Every group, on a subset build.
    let groups = w.checked(&app, "s1", "main", &["m1", "m0"], &files, Proof::Groups).await;
    assert_eq!(groups.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&groups).await?);
    Ok(())
}

/// What a pull request merged is what its builds up to its head commit said: a later build that CI skipped (it
/// carried the baseline) doesn't hide an earlier build's change, and a build of the branch after its merge (a reused
/// branch name) isn't what merged.
#[laravel::test]
async fn a_merge_takes_the_pull_requests_last_sent_version_up_to_its_head_commit(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(head_commit(app)).await
}

async fn head_commit(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let f1 =
        w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    // Its last commit changed nothing the suite reads: CI skipped it.
    let f2 = w.skipped(&app, "f2", "feature", &["f1", "m1", "m0"]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    // The branch name is used again after the merge.
    w.build_into(&app, "f9", "feature", "main", &["s1", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)]).await;

    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![("web/about".into(), "unchanged".into()), ("web/home".into(), "changed".into())]
    );
    assert_eq!(row(&merged, "web/home").await.source_blob, row(&f1, "web/home").await.source_blob, "f1's version");
    // The warning names the build that sent that version, not the skipped one at the head commit.
    let said = warnings(&merged);
    assert!(said.iter().any(|w| w.contains(&format!("from build #{} of feature", f1.number))), "{said:?}");
    assert!(!said.iter().any(|w| w.contains(&format!("build #{} ", f2.number))), "{said:?}");
    Ok(())
}

/// The pull request's build at its head commit is still running when the merge commit's build is finalized: the merge
/// commit's build waits for it rather than conclude from an older build, and goes on when it finishes, with its
/// versions.
#[laravel::test]
async fn a_merge_commit_build_waits_for_the_pull_requests_head_build(app: Application) -> laravel::Result<()> {
    Box::pin(waits_for_head(app)).await
}

async fn waits_for_head(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let f2 = w.receiving(&app, "f2", "feature", &["f1", "m1", "m0"]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    let merged = w.skipped_until(&app, "default", "s1", "main", &["m1", "m0"], "processing").await;

    // The head build finishes, and the merge commit's build goes on with its version.
    let f2 = w.send(&app, &f2, &[("web/home", BLUE)], &[]).await;
    let merged = Build::find_or_fail(merged.id).await?;
    assert_eq!(merged.state, "completed");
    assert_eq!(states(&merged).await?, vec![("web/home".into(), "changed".into())]);
    assert_eq!(row(&merged, "web/home").await.source_blob, row(&f2, "web/home").await.source_blob, "f2's version");
    assert!(!warnings(&merged).iter().any(|w| w.contains("hadn't finished")), "{:?}", warnings(&merged));
    Ok(())
}

/// The head build never finishes in time: after `MERGE_WAIT_MINUTES` the merge commit's build takes the pull
/// request's newest finished build, says so, and waits for a review even when that build changed nothing.
#[laravel::test]
async fn a_merge_commit_build_stops_waiting_and_holds_for_review(app: Application) -> laravel::Result<()> {
    Box::pin(stops_waiting(app)).await
}

async fn stops_waiting(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let run_after_the_wait = async |b: &Build| -> laravel::Result<Build> {
        let id = b.id;
        db::query!("UPDATE builds SET finalized_at = now() - interval '2 hours' WHERE id = {id}").update().await?;
        app::jobs::process_build::ProcessBuild { build_id: id }.dispatch().await?;
        Build::find_or_fail(id).await
    };
    // Its earlier build changed the home page.
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.receiving(&app, "f2", "feature", &["f1", "m1", "m0"]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    let merged = w.skipped_until(&app, "default", "s1", "main", &["m1", "m0"], "processing").await;
    let merged = run_after_the_wait(&merged).await?;
    assert_eq!(merged.state, "completed");
    assert_eq!(states(&merged).await?, vec![("web/home".into(), "changed".into())]);
    assert_eq!(merged.review_state, "pending");
    let said = warnings(&merged);
    assert!(
        said.iter().any(|w| w.contains("hadn't finished") && w.contains(&format!("build #{}", f1.number))),
        "{said:?}"
    );
    assert!(said.iter().any(|w| w.starts_with("1 snapshot this run didn't send is from")), "{said:?}");
    // Reviewed, so the next build on main doesn't carry its change as unreviewed (#280).
    w.approve(merged).await;

    // Another pull request whose earlier build changed nothing: unchanged, and still never approved on its own.
    w.build_into(&app, "q1", "quiet", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    w.receiving(&app, "q2", "quiet", &["q1", "m1", "m0"]).await;
    baselines::record_merge(w.project.id, "quiet", "main", "s2", Some("q2")).await?;
    let quiet = w.skipped_until(&app, "default", "s2", "main", &["m1", "m0"], "processing").await;
    let quiet = run_after_the_wait(&quiet).await?;
    assert!(states(&quiet).await?.iter().all(|(_, state)| state == "unchanged"), "{:?}", states(&quiet).await?);
    assert_eq!(
        (quiet.conclusion.as_deref(), quiet.review_state.as_str()),
        (Some("changes"), "pending"),
        "it never saw the head build: a person looks"
    );
    // Its check waits for that review rather than pass.
    let (status, conclusion, title) = app::forge::checks::check_state(&quiet, &w.project, None);
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");
    assert!(title.ends_with("waiting for review"), "{title}");
    Ok(())
}

/// The same content in other bytes (an image re-encoded with the same pixels: its fingerprint) isn't a change: the
/// merge commit's build keeps its baseline's row rather than carrying the pull request's.
#[laravel::test]
async fn a_merge_doesnt_carry_a_version_with_the_baselines_fingerprint(app: Application) -> laravel::Result<()> {
    Box::pin(same_fingerprint(app)).await
}

async fn same_fingerprint(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    // Another pull request made the same change in other bytes, approved, and merged first.
    let other = World { project: w.project.clone(), token: w.token.clone(), nonce: format!("{}-other", w.nonce) };
    let o1 = other.build_into(&app, "o1", "other", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.approve(o1.clone()).await;
    baselines::record_merge(w.project.id, "other", "main", "m2", Some("o1")).await?;

    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    let merged = w.skipped(&app, "s1", "main", &["m2", "m1", "m0"]).await;
    assert_eq!(merged.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&merged).await?);
    assert_eq!(row(&merged, "web/home").await.source_blob, row(&o1, "web/home").await.source_blob, "main's own");
    assert!(!warnings(&merged).iter().any(|w| w.contains("pull request merged")), "{:?}", warnings(&merged));
    Ok(())
}

/// Main's last build changed the home page and waits for a review; a pull request changed it again, was approved and
/// merged. The merge commit's build that skipped its jobs takes the pull request's head (the baseline its approval
/// made), not main's stale unreviewed version: nothing to review there (#279 with #280).
#[laravel::test]
async fn a_merged_approval_stands_over_mains_unreviewed_change(app: Application) -> laravel::Result<()> {
    Box::pin(merged_over_unreviewed(app)).await
}

async fn merged_over_unreviewed(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(m2.review_state, "pending");
    let f1 = w
        .build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", BLUE), ("web/about", RED)])
        .await;
    w.approve(f1).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    let merged = w.skipped(&app, "s1", "main", &["m2", "m1", "m0"]).await;
    assert!(states(&merged).await?.iter().all(|(_, state)| state == "unchanged"), "{:?}", states(&merged).await?);
    assert!(!warnings(&merged).iter().any(|w| w.contains("and not approved")), "{:?}", warnings(&merged));
    Ok(())
}

/// Several pull requests merged at one commit (a merge queue): each brings its own unreviewed changes, each one's
/// approvals become the base branch's, and where two disagree on a snapshot the build says so.
#[laravel::test]
async fn several_pull_requests_merged_at_one_commit_each_count(app: Application) -> laravel::Result<()> {
    Box::pin(several_merges(app)).await
}

async fn several_merges(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let parents = ["m1", "m0"];
    let base = [("web/home", RED), ("web/about", RED), ("web/contact", RED)];
    w.build(&app, "m1", "main", &["m0"], &base).await;
    w.build_into(&app, "a1", "a", "main", &parents, &[("web/home", GREEN), ("web/about", RED), ("web/contact", RED)])
        .await;
    let b = w
        .build_into(&app, "b1", "b", "main", &parents, &[("web/home", RED), ("web/about", BLUE), ("web/contact", RED)])
        .await;
    let c = w
        .build_into(&app, "c1", "c", "main", &parents, &[("web/home", BLUE), ("web/about", RED), ("web/contact", RED)])
        .await;
    let d = w
        .build_into(&app, "d1", "d", "main", &parents, &[("web/home", RED), ("web/about", RED), ("web/contact", GREEN)])
        .await;
    // b and d were approved; a and c weren't.
    w.approve(b).await;
    w.approve(d).await;
    // Merged in this order (a merge queue), c last: newest wins, not the branch names' order.
    for (minutes_ago, branch, head) in [(4, "a", "a1"), (3, "b", "b1"), (2, "d", "d1"), (1, "c", "c1")] {
        baselines::record_merge(w.project.id, branch, "main", "s1", Some(head)).await?;
        let pid = w.project.id;
        db::query!(
            "UPDATE merges SET created_at = now() - make_interval(mins => {minutes_ago}) \
             WHERE project_id = {pid} AND head_branch = {branch}"
        )
        .update()
        .await?;
    }
    let merged = w.skipped(&app, "s1", "main", &parents).await;
    assert_eq!(
        states(&merged).await?,
        vec![
            ("web/about".into(), "unchanged".into()),
            ("web/contact".into(), "unchanged".into()),
            ("web/home".into(), "changed".into())
        ]
    );
    let said = warnings(&merged);
    assert!(said.iter().any(|w| w.starts_with("web/home differs between")), "{said:?}");
    assert_eq!(row(&merged, "web/home").await.source_blob, row(&c, "web/home").await.source_blob, "c merged last");

    // Approved there, main holds every pull request's version: b's and d's approvals both moved at s1.
    w.approve(merged).await;
    let full = w
        .build(
            &app,
            "m3",
            "main",
            &["s1", "m1", "m0"],
            &[("web/home", BLUE), ("web/about", BLUE), ("web/contact", GREEN)],
        )
        .await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&full).await?);
    Ok(())
}

/// A snapshot the pull request removed is removed at the merge commit (waiting for a review), and one that failed in
/// its build keeps the baseline there, which the build says.
#[laravel::test]
async fn a_merge_carries_the_pull_requests_removals_and_names_its_failures(app: Application) -> laravel::Result<()> {
    Box::pin(removed_and_failed(app)).await
}

async fn removed_and_failed(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED), ("web/about", RED), ("web/contact", RED)]).await;
    let f1 = w
        .build_failing(
            &app,
            "f1",
            "feature",
            &["m1", "m0"],
            &[("web/home", GREEN), ("web/contact", BLUE)],
            &["web/contact"],
        )
        .await;
    assert_eq!(
        states(&f1).await?,
        vec![
            ("web/about".into(), "removed".into()),
            ("web/contact".into(), "failed".into()),
            ("web/home".into(), "changed".into())
        ]
    );
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![
            ("web/about".into(), "removed".into()),
            ("web/contact".into(), "unchanged".into()),
            ("web/home".into(), "changed".into())
        ]
    );
    let said = warnings(&merged);
    assert!(said.iter().any(|w| w.starts_with("2 snapshots this run didn't send are from")), "{said:?}");
    assert!(said.iter().any(|w| w.contains("failed in the pull request") && w.contains("web/contact")), "{said:?}");
    Ok(())
}

/// A pull request's later subset build that sent part of a group and skipped the rest (DocSpring's jest names have no
/// `/`, so the whole suite is one group): what it skipped says nothing, so an earlier build's unreviewed change to it
/// still comes through at the merge commit, and the merge commit's build waits for a review rather than approve itself.
#[laravel::test]
async fn a_partly_skipped_group_doesnt_hide_the_pull_requests_change(app: Application) -> laravel::Result<()> {
    Box::pin(partly_skipped(app)).await
}

async fn partly_skipped(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.jest(&app, "m1", "main", None, &["m0"], &[("A", "a"), ("B", "b")]).await;
    w.jest(&app, "f1", "feature", Some("main"), &["m1", "m0"], &[("A", "a2"), ("B", "b")]).await;
    // Its last commit ran only B's test: unchanged, and A skipped, which carries f1's unreviewed change to A (#280).
    let f2 = w.jest(&app, "f2", "feature", Some("main"), &["f1", "m1", "m0"], &[("B", "b")]).await;
    assert_eq!(states(&f2).await?, vec![("A".into(), "changed".into()), ("B".into(), "unchanged".into())]);
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    let merged = w.skipped_suite(&app, "jest", "s1", "main", &["m1", "m0"]).await;
    assert_eq!(states(&merged).await?, vec![("A".into(), "changed".into()), ("B".into(), "unchanged".into())]);
    assert_eq!(merged.review_state, "pending");

    // Had the last commit reverted A (sent, unchanged) while skipping B, the merge holds no change: the pull request's
    // head stands for A, not main's unreviewed change to it from the merge above (#280).
    w.jest(&app, "g1", "revert", Some("main"), &["m1", "m0"], &[("A", "a2"), ("B", "b")]).await;
    w.jest(&app, "g2", "revert", Some("main"), &["g1", "m1", "m0"], &[("A", "a")]).await;
    baselines::record_merge(w.project.id, "revert", "main", "s2", Some("g2")).await?;
    let reverted = w.skipped_suite(&app, "jest", "s2", "main", &["m1", "m0"]).await;
    assert_eq!(reverted.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&reverted).await?);
    Ok(())
}

/// A long-lived branch merged again counts only its builds since its previous merge into the base branch: a change
/// that merged the first time (and was approved there, then replaced by another pull request's) isn't merged again.
#[laravel::test]
async fn a_branch_merged_again_counts_only_its_builds_since_its_last_merge(app: Application) -> laravel::Result<()> {
    Box::pin(merged_again(app)).await
}

async fn merged_again(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let pid = w.project.id;
    w.jest(&app, "m1", "main", None, &["m0"], &[("home", "red"), ("about", "red")]).await;
    let d1 = w.jest(&app, "d1", "develop", Some("main"), &["m1", "m0"], &[("home", "green"), ("about", "red")]).await;
    baselines::record_merge(pid, "develop", "main", "s1", Some("d1")).await?;
    // Every request in a test shares one transaction's now(): the first merge, and the build before it, come earlier.
    let d1_id = d1.id;
    db::query!("UPDATE builds SET created_at = now() - interval '2 hours' WHERE id = {d1_id}").update().await?;
    db::query!(
        "UPDATE merges SET created_at = now() - interval '1 hour' WHERE project_id = {pid} AND merge_commit = 's1'"
    )
    .update()
    .await?;
    let s1 = w.skipped_suite(&app, "jest", "s1", "main", &["m1", "m0"]).await;
    assert_eq!(states(&s1).await?[1], ("home".into(), "changed".into()));
    w.approve(s1).await;
    // Another pull request changes the home page again, approved, merged at m2.
    let o1 = w.jest(&app, "o1", "other", Some("main"), &["s1", "m1"], &[("home", "blue"), ("about", "red")]).await;
    w.approve(o1).await;
    baselines::record_merge(pid, "other", "main", "m2", Some("o1")).await?;

    // develop's next build ran only the about page's test, and merges at s2.
    w.jest(&app, "d2", "develop", Some("main"), &["m2", "s1", "m1"], &[("about", "blue")]).await;
    baselines::record_merge(pid, "develop", "main", "s2", Some("d2")).await?;
    let s2 = w.skipped_suite(&app, "jest", "s2", "main", &["m2", "s1", "m1"]).await;
    assert_eq!(
        states(&s2).await?,
        vec![("about".into(), "changed".into()), ("home".into(), "unchanged".into())],
        "d1's home page merged at s1: it isn't merged again over o1's"
    );
    Ok(())
}

/// A merge delivered again after the branch name was reused copies nothing of the new branch's approvals at the old
/// merge commit.
#[laravel::test]
async fn a_merge_delivered_again_copies_only_what_the_pull_request_had_approved(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(redelivered(app)).await
}

async fn redelivered(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.approve(f1).await;
    assert_eq!(baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?, 1);
    // The branch name is used again, and its new pull request's change approved.
    let f9 = w.build_into(&app, "f9", "feature", "main", &["s1", "m1"], &[("web/home", BLUE)]).await;
    w.approve(f9).await;
    assert_eq!(baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?, 0);
    Ok(())
}

/// The pull request's build is approved only after the merge was recorded (its head build finished after the merge,
/// then someone approved it): the approval reaches main at the merge commit then, so the merge commit's skipped build
/// and main's later builds compare with it.
#[laravel::test]
async fn an_approval_after_the_merge_reaches_the_base_branch(app: Application) -> laravel::Result<()> {
    Box::pin(late_approval(app)).await
}

async fn late_approval(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    w.approve(f1).await;
    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(merged.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&merged).await?);
    let full = w.build(&app, "m3", "main", &["s1", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&full).await?);
    Ok(())
}

/// An older pull request build approved after the head build (someone working through a queue of superseded builds)
/// doesn't take over main's baseline: the head's approval stands, and an older approval never covers a newer change
/// still waiting for review.
#[laravel::test]
async fn a_late_approval_of_an_older_build_doesnt_override_the_heads(app: Application) -> laravel::Result<()> {
    Box::pin(older_late_approval(app)).await
}

async fn older_late_approval(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let f2 = w.build_into(&app, "f2", "feature", "main", &["f1", "m1", "m0"], &[("web/home", BLUE)]).await;
    w.approve(f2).await;
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f2")).await?;
    w.approve(f1).await;
    let full = w.build(&app, "m3", "main", &["s1", "m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "the head's approval stands: {:?}", states(&full).await?);

    Ok(())
}

/// The head build's change wasn't reviewed: approving an older build late doesn't make main's baseline that older
/// version over the head's change, which waits for review on main.
#[laravel::test]
async fn a_late_approval_of_an_older_build_doesnt_cover_a_newer_change(app: Application) -> laravel::Result<()> {
    Box::pin(older_late_approval_unreviewed_head(app)).await
}

async fn older_late_approval_unreviewed_head(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let g1 = w.build_into(&app, "g1", "other", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.build_into(&app, "g2", "other", "main", &["g1", "m1", "m0"], &[("web/home", BLUE)]).await;
    baselines::record_merge(w.project.id, "other", "main", "s2", Some("g2")).await?;
    w.approve(g1).await;
    let after = w.build(&app, "m4", "main", &["s2", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(after.conclusion.as_deref(), Some("changes"), "GREEN isn't main's: {:?}", states(&after).await?);
    Ok(())
}

/// A version the pull request approved that never reached main at the merge (approved before this release copied
/// late approvals) is carried at the merge commit and approved there under the pull request's review: no second review
/// for content the pull request already approved.
#[laravel::test]
async fn a_merge_carries_an_approved_version_main_never_got_as_approved(app: Application) -> laravel::Result<()> {
    Box::pin(approved_not_copied(app)).await
}

async fn approved_not_copied(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let pid = w.project.id;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let f1 = w.build_into(&app, "f1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    baselines::record_merge(pid, "feature", "main", "s1", Some("f1")).await?;
    let f1_id = f1.id;
    w.approve(f1).await;
    // As if the approval had never been copied to main.
    db::query!("DELETE FROM baselines WHERE project_id = {pid} AND approval = 'merged' AND commit_sha = 's1'")
        .delete()
        .await?;
    let review_id: Option<i64> =
        db::query!("SELECT id FROM reviews WHERE build_id = {f1_id} ORDER BY id DESC LIMIT 1").scalar().await?;

    let merged = w.skipped(&app, "s1", "main", &["m1", "m0"]).await;
    assert_eq!(states(&merged).await?, vec![("web/home".into(), "changed".into())]);
    assert_eq!(merged.review_state, "approved", "its pull request approved this content");
    let home = row(&merged, "web/home").await;
    assert_eq!(home.review.as_deref(), Some("approved"));
    let (merged_id, home_id) = (merged.id, home.id);
    let recorded: Option<i64> = db::query!(
        "SELECT review_id FROM baselines WHERE build_id = {merged_id} AND snapshot_id = {home_id} AND approval = 'merged'"
    )
    .scalar()
    .await?;
    assert_eq!(recorded, review_id, "under the pull request's review");
    let full = w.build(&app, "m3", "main", &["s1", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(full.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&full).await?);
    Ok(())
}

/// DocSpring's jest suite: text snapshots split out of Jest `.snap` files (`visualci upload --from jest`) into a
/// subset build named "jest". main's run of the suite is skipped (its inputs unchanged since the pull request's run),
/// and finalizes an empty subset build at the merge commit. There, the pull request's approved change is main's
/// baseline (unchanged), its unreviewed change waits for a review, and a later pull request built on main shows
/// neither as its own; once main's build is approved, nothing.
#[laravel::test]
async fn a_skipped_jest_suite_at_a_merge_commit_takes_the_pull_requests_text_snapshots(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(jest_merge(app)).await
}

async fn jest_merge(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let old = [
        ("Button renders 1", "<button>Save</button>"),
        ("Button label 1", "\"Save\""),
        ("Modal renders 1", "<div class=\"modal\" />"),
    ];
    let new = [
        ("Button renders 1", "<button>Save now</button>"),
        ("Button label 1", "\"Save now\""),
        ("Modal renders 1", "<div class=\"modal\" />"),
    ];
    let m1 = w.jest(&app, "m1", "main", None, &["m0"], &old).await;
    assert_eq!(m1.review_state, "auto_approved");
    let p1 = w.jest(&app, "p1", "feature", Some("main"), &["m1", "m0"], &new).await;
    assert_eq!(
        states(&p1).await?,
        vec![
            ("Button label 1".into(), "changed".into()),
            ("Button renders 1".into(), "changed".into()),
            ("Modal renders 1".into(), "unchanged".into())
        ]
    );
    // The reviewer approves the markup change and leaves the label's.
    let renders = row(&p1, "Button renders 1").await;
    reviews::review(p1, None, &reviews::Via::default(), "approve", Some(vec![renders.id]), None).await?.unwrap();
    baselines::record_merge(w.project.id, "feature", "main", "s1", Some("p1")).await?;

    let merged = w.skipped_suite(&app, "jest", "s1", "main", &["m1", "m0"]).await;
    assert_eq!(
        states(&merged).await?,
        vec![
            ("Button label 1".into(), "changed".into()),
            ("Button renders 1".into(), "unchanged".into()),
            ("Modal renders 1".into(), "unchanged".into())
        ]
    );
    assert_eq!(merged.review_state, "pending");
    let label = row(&merged, "Button label 1").await;
    assert_eq!((label.kind.as_str(), label.render_id), ("text", None), "compared as text, never drawn");

    // A pull request built on main after the merge: the approved change is main's, not the pull request's.
    let q1 = w.jest(&app, "q1", "next", Some("main"), &["s1", "m1", "m0"], &new).await;
    let q1_states = states(&q1).await?;
    assert_eq!(q1_states[1], ("Button renders 1".into(), "unchanged".into()), "{q1_states:?}");
    // Once main's build is approved, the next one shows nothing.
    w.approve(merged).await;
    let q2 = w.jest(&app, "q2", "next", Some("main"), &["s1", "m1", "m0"], &new).await;
    assert_eq!(q2.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&q2).await?);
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

/// The baseline rows a build recorded for a snapshot: (approval, approved_by, review_id).
async fn rows_of(build: &Build, name: &str) -> laravel::Result<Vec<(String, Option<i64>, Option<i64>)>> {
    let id = build.id;
    let rows =
        db::query!("SELECT approval, approved_by, review_id FROM baselines WHERE build_id = {id} AND name = {name}")
            .select()
            .await?;
    rows.iter().map(|r| Ok((r.try_get("approval")?, r.try_get("approved_by")?, r.try_get("review_id")?))).collect()
}

/// The newest review's id on a build.
async fn last_review(build: &Build) -> laravel::Result<i64> {
    let id = build.id;
    Ok(db::query!("SELECT MAX(id) FROM reviews WHERE build_id = {id}").scalar().await?.unwrap_or_default())
}

/// DocSpring PR #1487: a pull request approves a new snapshot, main moves on, and the rebased pull request's build
/// sends the same file again. The anchor is now main's newer build, so the branch's earlier approval no longer counts
/// as a baseline and the snapshot is added again: it carries the earlier approval, attributed to its reviewer and
/// review, and the build is approved (its check passes).
#[laravel::test]
async fn a_rebased_branch_carries_its_approval_of_an_identical_added_snapshot(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let p1 = review_as(p1, Some(ada.id), "approve", &[]).await?;
    assert_eq!(p1.review_state, "approved");
    let review = last_review(&p1).await?;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    assert!(m2.id > p1.id);

    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(p2.base_build_id, Some(m2.id));
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", Some("approved")));
    assert_eq!(rows_of(&p2, "web/new").await?, vec![("carried".to_string(), Some(ada.id), Some(review))]);
    assert_eq!((p2.conclusion.as_deref(), p2.review_state.as_str()), (Some("changes"), "approved"));
    // The check says where the approval came from.
    let org = app::models::Organization::find_or_fail(w.project.organization_id).await?;
    let check = app::forge::checks::check_for(&p2, &w.project, &org).await?;
    assert_eq!(check.conclusion.as_deref(), Some("success"));
    let line = format!("1 change approved earlier on this branch by Ada (build #{}).", p1.number);
    assert!(check.summary.contains(&line), "{}", check.summary);
    Ok(())
}

/// Part 1 of the same report: `approved_elsewhere` finds an added snapshot's approval on its own branch's earlier
/// build, as it does on other branches.
#[laravel::test]
async fn approved_elsewhere_finds_an_added_snapshots_approval_earlier_on_its_branch(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let p1 = review_as(p1, Some(ada.id), "approve", &[]).await?;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!(new.state, "added");
    let found = baselines::approved_elsewhere(p2.id).await?;
    let hint = found.get(&new.id).expect("the earlier approval on the branch is found");
    assert_eq!((hint.branch.as_str(), hint.build), ("feature", p1.number));
    assert_eq!(hint.snapshot_id, snapshot(&p1, "web/new").await?.pid);
    assert_eq!(hint.approved_by.as_deref(), Some("Ada"));
    Ok(())
}

/// The same test's images with bytes of their own: the same pixels (and fingerprints) as `w`'s, another file.
fn reencoded(w: &World) -> World {
    World { project: w.project.clone(), token: w.token.clone(), nonce: format!("{}-again", w.nonce) }
}

/// A changed snapshot carries an approval when the reviewer saw this very diff: the same new version over the same base.
/// (The same file passes already when it's compared, as an image approved on the branch: here the new version is
/// another file with the same pixels, as a re-encoded screenshot or a PDF drawn by a newer renderer would be.)
#[laravel::test]
async fn a_rebased_branch_carries_its_approval_of_an_identical_change(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(states(&p1).await?, vec![("web/home".into(), "changed".into())]);
    let p1 = w.approve(p1).await;
    let review = last_review(&p1).await?;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;

    let p2 = reencoded(&w).build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    let home = snapshot(&p2, "web/home").await?;
    assert_ne!(home.source_blob, snapshot(&p1, "web/home").await?.source_blob, "another file");
    assert_eq!(
        (home.state.as_str(), home.review.as_deref()),
        ("changed", Some("approved")),
        "red to green, as approved"
    );
    assert_eq!(rows_of(&p2, "web/home").await?, vec![("carried".to_string(), None, Some(review))]);
    assert_eq!(p2.review_state, "approved");
    Ok(())
}

/// Review of #289: once the branch approved another version, going back to an older approved one is a regression
/// (the fix of a change approved by mistake, undone): it waits for review. A pull request branch: green to blue
/// approved, blue to green approved, then green to blue again.
#[laravel::test]
async fn a_change_the_branch_moved_away_from_doesnt_carry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.approve(p1).await;
    let p2 = w.build_into(&app, "p2", "feature", "main", &["p1", "m1", "m0"], &[("web/home", BLUE)]).await;
    w.approve(p2).await;
    let p3 = w.build_into(&app, "p3", "feature", "main", &["p2", "p1", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!(states(&p3).await?, vec![("web/home".into(), "changed".into())]);
    w.approve(p3).await;
    let p4 = w.build_into(&app, "p4", "feature", "main", &["p3", "p2", "p1", "m1", "m0"], &[("web/home", BLUE)]).await;
    let home = snapshot(&p4, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None), "the regression waits for review");
    assert_eq!(p4.review_state, "pending");
    Ok(())
}

/// The same on the default branch: a change approved by mistake, its fix approved, and the bug back.
#[laravel::test]
async fn a_regression_on_the_default_branch_doesnt_carry_the_mistaken_approval(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    w.approve(m2).await;
    let m3 = w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", RED)]).await;
    assert_eq!(states(&m3).await?, vec![("web/home".into(), "changed".into())]);
    w.approve(m3).await;
    let m4 = w.build(&app, "m4", "main", &["m3", "m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    let home = snapshot(&m4, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None));
    assert_eq!(m4.review_state, "pending");
    Ok(())
}

/// The same new version over a different base is a different diff: it waits for review, with the earlier approval as
/// a hint.
#[laravel::test]
async fn a_change_over_a_different_base_waits_with_the_earlier_approval_as_a_hint(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    let p1 = w.approve(p1).await;
    // main changes the page meanwhile, and that's approved.
    let m2 = w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", BLUE)]).await;
    assert_eq!(m2.review_state, "pending");
    w.approve(m2).await;

    let p2 = reencoded(&w).build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    let home = snapshot(&p2, "web/home").await?;
    assert_eq!((home.state.as_str(), home.review.as_deref()), ("changed", None), "not carried: blue to green");
    assert_eq!(rows_of(&p2, "web/home").await?, vec![]);
    assert_eq!(p2.review_state, "pending");
    let found = baselines::approved_elsewhere(p2.id).await?;
    assert_eq!(found.get(&home.id).map(|h| h.build), Some(p1.number), "the earlier approval stays a hint");
    Ok(())
}

/// Another branch's approval of the same content is a hint only: it approves nothing.
#[laravel::test]
async fn another_branchs_approval_of_the_same_content_is_only_a_hint(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let x =
        w.build_into(&app, "x1", "feature-x", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let x = w.approve(x).await;
    let y =
        w.build_into(&app, "y1", "feature-y", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let new = snapshot(&y, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None));
    assert_eq!(y.review_state, "pending");
    assert_eq!(recorded(&y).await?, 0);
    let found = baselines::approved_elsewhere(y.id).await?;
    assert_eq!(found.get(&new.id).map(|h| (h.branch.as_str(), h.build)), Some(("feature-x", x.number)));
    Ok(())
}

/// An approval a later build of the branch rejected for the same content no longer carries (nor shows as a hint): the
/// newest verdict stands, and the snapshot waits for review.
#[laravel::test]
async fn an_approval_a_later_rejection_superseded_doesnt_carry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    w.approve(p1).await;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review.as_deref(), Some("approved"), "carried");
    // The reviewer looks again and rejects it after all.
    let p2 = review_as(p2, None, "reject", &["web/new"]).await?;
    assert_eq!(p2.review_state, "rejected");

    w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", RED)]).await;
    let p3 = w
        .build_into(&app, "p3", "feature", "main", &["m3", "m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    let new = snapshot(&p3, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None), "the rejection isn't carried either");
    assert_eq!(p3.review_state, "pending");
    assert!(!baselines::approved_elsewhere(p3.id).await?.contains_key(&new.id), "no hint from a superseded approval");
    Ok(())
}

/// An approval withdrawn in its own build (rejected afterwards) doesn't carry.
#[laravel::test]
async fn a_withdrawn_approval_doesnt_carry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let p1 = w.approve(p1).await;
    let p1 = review_as(p1, None, "reject", &["web/new"]).await?;
    assert_eq!(recorded(&p1).await?, 0, "the approval's baseline was withdrawn");
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None));
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// The pull request of the rebase tests: main at m1, the branch adds `web/new` (approved) at p1, main moves to m2.
async fn approved_then_rebased(w: &World, app: &Application) -> laravel::Result<Build> {
    w.build(app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    let p1 = w.approve(p1).await;
    w.build(app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    Ok(p1)
}

/// Review of #289: an open comment thread blocks approving a snapshot, so it blocks carrying an approval too.
#[laravel::test]
async fn an_open_comment_thread_keeps_a_snapshot_from_carrying(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let p1 = approved_then_rebased(&w, &app).await?;
    let (project_id, pid, build_id) = (w.project.id, laravel::str::uuid7(), p1.id);
    db::query!(
        "INSERT INTO comment_threads (pid, project_id, branch, snapshot_name, build_id) \
         VALUES ({pid}, {project_id}, 'feature', 'web/new', {build_id})"
    )
    .insert()
    .await?;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review, None);
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// Review of #289: a carried approval stands only while the approval it came from does. p1 approves, p2 carries it,
/// p1's approval is withdrawn: p3 doesn't carry it from p2.
#[laravel::test]
async fn a_withdrawn_approval_doesnt_carry_through_its_carried_copy(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let p1 = approved_then_rebased(&w, &app).await?;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review.as_deref(), Some("approved"), "carried");
    review_as(p1, None, "reject", &["web/new"]).await?;
    w.build(&app, "m3", "main", &["m2", "m1", "m0"], &[("web/home", RED)]).await;
    let p3 = w
        .build_into(&app, "p3", "feature", "main", &["m3", "m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    assert_eq!(snapshot(&p3, "web/new").await?.review, None);
    assert_eq!(p3.review_state, "pending");
    Ok(())
}

/// Review of #289: a build that concludes after a newer build of the branch rejected the content doesn't carry it.
#[laravel::test]
async fn a_build_concluding_late_doesnt_carry_what_a_newer_build_rejected(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    approved_then_rebased(&w, &app).await?;
    let files = [("web/home", RED), ("web/new", GREEN)];
    let slow =
        Box::pin(w.start(&app, "p2", "feature", Some(("main", Some(1))), &["m2", "m1", "m0"], &files, json!({}))).await;
    let p3 = w.build_into(&app, "p3", "feature", "main", &["m2", "m1", "m0"], &files).await;
    assert_eq!(snapshot(&p3, "web/new").await?.review.as_deref(), Some("approved"), "carried");
    review_as(p3, None, "reject", &["web/new"]).await?;
    let p2 = Box::pin(w.finish(&app, &slow)).await;
    assert_eq!(snapshot(&p2, "web/new").await?.review, None);
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// Second review of #289: what counts is when the rejection was made, not which build it's in. A newer build's
/// approval, then the same content rejected on an older build still waiting: the approval doesn't carry.
#[laravel::test]
async fn a_rejection_on_an_older_build_made_after_the_approval_stops_it(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let files = [("web/home", RED), ("web/new", GREEN)];
    let older = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &files).await;
    let newer = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &files).await;
    assert!(older.id < newer.id);
    assert_eq!(snapshot(&newer, "web/new").await?.state, "added");
    w.approve(newer).await;
    review_as(older, None, "reject", &["web/new"]).await?;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w.build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &files).await;
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None));
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// Review of #289: a build with a failed snapshot concludes failed, and carries nothing.
#[laravel::test]
async fn a_build_with_a_failure_carries_nothing(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    approved_then_rebased(&w, &app).await?;
    let p2 = w
        .build_failing(
            &app,
            "p2",
            "feature",
            &["m2", "m1", "m0"],
            &[("web/home", RED), ("web/new", GREEN), ("web/missing", [9, 9, 9])],
            &["web/missing"],
        )
        .await;
    assert_eq!(snapshot(&p2, "web/missing").await?.state, "failed");
    assert_eq!(p2.conclusion.as_deref(), Some("failed"));
    assert_eq!(snapshot(&p2, "web/new").await?.review, None);
    assert_eq!(recorded(&p2).await?, 0);
    Ok(())
}

/// A visualci.yml item waiting for review keeps the build pending, whatever carried.
#[laravel::test]
async fn a_pending_visualci_yml_item_keeps_a_carried_build_pending(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    approved_then_rebased(&w, &app).await?;
    let config =
        json!({ "ignore": [{ "snapshots": "web/**", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] }] });
    let p2 = w
        .build_with(
            &app,
            "p2",
            "feature",
            "main",
            &["m2", "m1", "m0"],
            &[("web/home", RED), ("web/new", GREEN)],
            json!({ "config": config }),
        )
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review.as_deref(), Some("approved"), "carried");
    let all = app::domain::snapshots::of_build(p2.id).await?;
    assert!(all.iter().any(|s| s.platform == "visualci" && s.review.is_none()), "a visualci.yml item waits");
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// Only some changes carried: the rest wait, and so does the build.
#[laravel::test]
async fn a_partly_carried_build_waits_for_the_rest(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    approved_then_rebased(&w, &app).await?;
    let p2 = w
        .build_into(
            &app,
            "p2",
            "feature",
            "main",
            &["m2", "m1", "m0"],
            &[("web/home", RED), ("web/new", GREEN), ("web/other", BLUE)],
        )
        .await;
    assert_eq!(snapshot(&p2, "web/new").await?.review.as_deref(), Some("approved"));
    assert_eq!(snapshot(&p2, "web/other").await?.review, None);
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// An approval in another environment of the branch (a CI job that names its own) doesn't carry.
#[laravel::test]
async fn another_environments_approval_doesnt_carry(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let files = [("web/home", RED), ("web/new", GREEN)];
    let staging =
        w.build_with(&app, "p1", "feature", "main", &["m1", "m0"], &files, json!({ "environment": "staging" })).await;
    assert_eq!(staging.environment, "staging");
    w.approve(staging).await;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w.build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &files).await;
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None));
    assert_eq!(p2.review_state, "pending");
    Ok(())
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
