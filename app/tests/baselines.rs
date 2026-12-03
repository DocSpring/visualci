//! Nothing becomes a baseline unreviewed: only the default branch's first build is approved on its own, a pull
//! request branch's first build waits for review, and a branch's approvals reach the default branch only when its pull
//! request merges (`baselines::record_merge`, at the merge commit). A build never takes another branch's approvals.

use app::domain::{baselines, reviews};
use app::models::{Build, Project};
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

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];

struct World {
    project: Project,
    token: String,
}

async fn world() -> laravel::Result<World> {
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
    Ok(World { project, token })
}

impl World {
    /// A finished CI build of these images on `branch` at `commit`, with these ancestor commits.
    async fn build(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
    ) -> Build {
        // Boxed: the test's own future would otherwise outgrow a test thread's stack.
        Box::pin(self.build_inner(app, commit, branch, parents, files)).await
    }

    async fn build_inner(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
    ) -> Build {
        let auth = format!("Bearer {}", self.token);
        let created = app
            .post("/api/v1/builds")
            .header("authorization", &auth)
            .json(json!({ "commit": commit, "branch": branch, "parent_commits": parents }))
            .await;
        created.assert_ok();
        let id = created.json()["id"].as_str().unwrap().to_string();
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
        for (s, bytes) in registered.json()["snapshots"].as_array().unwrap().iter().zip(bodies) {
            if let Some(url) = s["upload_url"].as_str() {
                let r = reqwest::Client::new()
                    .put(url)
                    .header("content-type", "image/png")
                    .body(bytes)
                    .send()
                    .await
                    .unwrap();
                assert!(r.status().is_success());
            }
        }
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
    let moved = baselines::record_merge(w.project.id, "feature", "main", "s1").await?;
    assert_eq!(moved, 1);
    let after = w.build(&app, "m3", "main", &["s1", "m1", "m0"], &[("web/home", GREEN), ("web/about", RED)]).await;
    assert_eq!(after.conclusion.as_deref(), Some("unchanged"), "{:?}", states(&after).await?);
    Ok(())
}
