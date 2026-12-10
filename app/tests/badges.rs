//! README badges (sc-8901): a public project's coverage and status from its default branch, in shields.io's styles;
//! a private or unknown project's neutral badge, the same for both; and a purge of every badge URL when a
//! default-branch build changes.

use app::domain::reviews;
use app::models::{Build, Organization, Project};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::ci_builds::{png, send};

struct World {
    org: Organization,
    project: Project,
    token: String,
}

async fn world(public: bool) -> laravel::Result<World> {
    fixtures::blob_store().await?;
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "web").await?;
    let project_id = project.id;
    db::query!("UPDATE projects SET public = {public} WHERE id = {project_id}").update().await?;
    let token = fixtures::project_token(&project).await?;
    Ok(World { org, project, token })
}

impl World {
    /// A finished CI build of these images.
    async fn build(
        &self,
        app: &Application,
        commit: &str,
        branch: &str,
        parents: &[&str],
        files: &[(&str, [u8; 3])],
    ) -> Build {
        let files: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, rgb)| (*n, png(*rgb))).collect();
        let build =
            json!({ "name": "default", "commit": commit, "branch": branch, "parent_commits": parents, "mode": "ci" });
        let done = send(app, &self.token, build, &files).await;
        assert_eq!(done["state"], "completed", "{done}");
        let pid: laravel::str::Uuid = done["id"].as_str().unwrap().parse().unwrap();
        Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
    }

    fn path(&self, file: &str) -> String {
        format!("/badge/{}/{}{file}", self.org.slug, self.project.slug)
    }
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

fn header(r: &laravel::testing::TestResponse, name: &str) -> String {
    r.header(name).unwrap_or_default().to_string()
}

/// The badge's accessible name: `label: message`.
fn title(r: &laravel::testing::TestResponse) -> String {
    let text = r.text();
    let start = text.find("<title>").map(|i| i + 7).unwrap_or(0);
    text[start..].split("</title>").next().unwrap_or_default().to_string()
}

#[laravel::test]
async fn a_public_projects_badges_follow_its_default_branch(app: Application) -> laravel::Result<()> {
    Box::pin(follows(app)).await
}

async fn follows(app: Application) -> laravel::Result<()> {
    let w = world(true).await?;
    let none = app.get(w.path(".svg")).await;
    none.assert_ok();
    assert_eq!(title(&none), "visual tests: no builds");
    assert_eq!(title(&app.get(w.path("/status.svg")).await), "visual tests: no builds");

    // The first build is the baseline: approved as it is
    w.build(&app, "A", "main", &[], &[("home", RED), ("about", GREEN)]).await;
    let coverage = app.get(w.path(".svg")).await;
    coverage.assert_ok();
    assert_eq!(title(&coverage), "visual tests: 2 snapshots");
    assert_eq!(header(&coverage, "content-type"), "image/svg+xml; charset=utf-8");
    assert_eq!(header(&coverage, "cache-control"), "public, max-age=60, s-maxage=86400");
    assert_eq!(header(&coverage, "access-control-allow-origin"), "*");
    assert_eq!(header(&coverage, "x-content-type-options"), "nosniff");
    assert!(header(&coverage, "content-security-policy").contains("sandbox"));
    assert_eq!(title(&app.get(w.path("/status.svg")).await), "visual tests: passing");

    // A change waiting for review counts only once it's approved
    let second = w.build(&app, "B", "main", &["A"], &[("home", RED), ("about", GREEN), ("pricing", BLUE)]).await;
    assert_eq!(title(&app.get(w.path(".svg")).await), "visual tests: 2 snapshots");
    Box::pin(reviews::review(second, None, &reviews::Via::default(), "approve", None, None)).await?.expect("reviewed");
    assert_eq!(title(&app.get(w.path(".svg")).await), "visual tests: 3 snapshots");

    // Another branch changes nothing
    w.build(&app, "C", "feature", &["B"], &[("home", BLUE)]).await;
    assert_eq!(title(&app.get(w.path(".svg")).await), "visual tests: 3 snapshots");

    // The newest default-branch build failing (here: never finalized) turns the status red; the count stays
    let failed = w.build(&app, "D", "main", &["B"], &[("home", RED), ("about", GREEN), ("pricing", BLUE)]).await;
    let id = failed.id;
    db::query!("UPDATE builds SET state = 'failed', conclusion = 'failed', error_code = 'timed_out' WHERE id = {id}")
        .update()
        .await?;
    assert_eq!(title(&app.get(w.path("/status.svg")).await), "visual tests: failing");
    assert_eq!(title(&app.get(w.path(".svg")).await), "visual tests: 3 snapshots");

    // Each style, and shields.io's endpoint JSON
    for style in ["flat", "flat-square", "for-the-badge"] {
        let r = app.get(format!("{}?style={style}", w.path(".svg"))).await;
        r.assert_ok();
        assert!(r.text().starts_with("<svg"), "{style}: {}", r.text());
    }
    let tall = app.get(format!("{}?style=for-the-badge", w.path(".svg"))).await.text();
    assert!(tall.contains("height=\"28\""), "for-the-badge is 28 high: {tall}");
    let endpoint = app.get(w.path("/status.json")).await;
    endpoint.assert_ok();
    assert_eq!(header(&endpoint, "content-type"), "application/json");
    let body = endpoint.json();
    assert_eq!((body["schemaVersion"].as_i64(), body["label"].as_str()), (Some(1), Some("visual tests")));
    assert_eq!(body["message"], "failing");
    assert!(body["logoSvg"].as_str().unwrap().starts_with("<svg"));
    Ok(())
}

#[laravel::test]
async fn a_private_project_looks_like_one_that_isnt_there(app: Application) -> laravel::Result<()> {
    Box::pin(private(app)).await
}

async fn private(app: Application) -> laravel::Result<()> {
    let w = world(false).await?;
    w.build(&app, "A", "main", &[], &[("home", RED)]).await;
    for (file, json) in [(".svg", false), ("/status.svg", false), (".json", true), ("/status.json", true)] {
        let private = app.get(w.path(file)).await;
        let missing = app.get(format!("/badge/{}/no-such-project{file}", w.org.slug)).await;
        let no_org = app.get(format!("/badge/no-such-org/web{file}")).await;
        for r in [&private, &missing, &no_org] {
            r.assert_ok();
            assert_eq!(r.text(), private.text(), "{file}: the same bytes");
            for h in ["content-type", "cache-control", "access-control-allow-origin", "content-security-policy"] {
                assert_eq!(header(r, h), header(&private, h), "{file}: the same {h}");
            }
        }
        assert_eq!(header(&private, "cache-control"), "public, max-age=60, s-maxage=60");
        if json {
            assert_eq!(private.json()["message"], "unknown");
        } else {
            assert_eq!(title(&private), "visual tests: unknown");
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_badge_url_has_only_its_own_answers(app: Application) -> laravel::Result<()> {
    let w = world(true).await?;
    // Any other query string: the URL without it, so a purge can name every cached answer
    for query in ["?utm_source=readme", "?style=plastic", "?style=flat&x=1"] {
        let r = app.get(format!("{}{query}", w.path(".svg"))).await;
        r.assert_status(301);
        assert_eq!(header(&r, "location"), w.path(".svg"), "{query}");
    }
    let r = app.get(format!("{}?style=flat", w.path("/status.json"))).await;
    r.assert_status(301);
    assert_eq!(header(&r, "location"), w.path("/status.json"));
    app.get(w.path(".png")).await.assert_status(404);
    app.get(w.path("/coverage.svg")).await.assert_status(404);
    Ok(())
}

#[laravel::test]
async fn a_renamed_organizations_old_badge_urls_redirect(app: Application) -> laravel::Result<()> {
    Box::pin(renamed(app)).await
}

async fn renamed(app: Application) -> laravel::Result<()> {
    let w = world(true).await?;
    w.build(&app, "A", "main", &[], &[("home", RED)]).await;
    let (old, new) = (w.org.slug.clone(), format!("{}-hq", w.org.slug));
    app::auth::orgs::rename(w.org.id, &new).await?;
    let r = app.get(format!("/badge/{old}/web/status.svg?style=flat-square")).await;
    r.assert_status(301);
    assert_eq!(header(&r, "location"), format!("/badge/{new}/web/status.svg?style=flat-square"));
    assert_eq!(title(&app.get(format!("/badge/{new}/web.svg")).await), "visual tests: 1 snapshot");
    Ok(())
}

#[laravel::test]
async fn a_default_branch_builds_purge_names_every_badge_url(app: Application) -> laravel::Result<()> {
    Box::pin(purges(app)).await
}

async fn purges(app: Application) -> laravel::Result<()> {
    let w = world(true).await?;
    let main = w.build(&app, "A", "main", &[], &[("home", RED)]).await;
    let branch = w.build(&app, "B", "feature", &["A"], &[("home", GREEN)]).await;
    let purge = |id| app::jobs::purge_gallery::PurgeGallery { build_id: Some(id), project_id: None, urls: vec![] };
    let urls = purge(main.id).plan().await?.urls;
    let base = app::http::api::builds::app_url();
    let expected = app::domain::badges::urls(&base, &w.org.slug, "web");
    assert_eq!(expected.len(), 10);
    for url in &expected {
        assert!(urls.contains(url), "{url} in {urls:?}");
    }
    let urls = purge(branch.id).plan().await?.urls;
    assert!(!urls.iter().any(|u| u.contains("/badge/")), "another branch's build: {urls:?}");
    Ok(())
}
