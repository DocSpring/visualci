//! The flaky hint (sc-8876): a change whose content differs between runs of the same commit, or flips back and forth
//! over the recent builds of its branch or of the default branch, is marked flaky. Runs a few pixels apart that the
//! comparison found the same as their baseline count as the same version.

use app::{
    domain::flaky,
    models::{Build, User},
    testing::fixtures,
};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

/// A 200x150 white image with a coloured square, and its top-left pixel `tweak` levels darker: a few pixels apart from
/// the untweaked image, well under any threshold, but another file and another fingerprint.
fn png(rgb: [u8; 3], tweak: u8) -> Vec<u8> {
    let mut img = image::RgbImage::from_pixel(200, 150, image::Rgb([255, 255, 255]));
    for x in 90..110 {
        for y in 60..80 {
            // PHOTO draws detail in the square, a picture where GREY is its placeholder
            let shade = u8::try_from((x * 37 + y * 91) % 200 + 20).unwrap();
            img.put_pixel(x, y, image::Rgb(if rgb == PHOTO { [shade; 3] } else { rgb }));
        }
    }
    img.put_pixel(0, 0, image::Rgb([255 - tweak; 3]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const YELLOW: [u8; 3] = [255, 255, 0];
const CYAN: [u8; 3] = [0, 255, 255];
const MAGENTA: [u8; 3] = [255, 0, 255];
/// A placeholder's flat grey, and a picture's detail in its place ([`png`]).
const GREY: [u8; 3] = [230, 230, 230];
const PHOTO: [u8; 3] = [1, 2, 3];

async fn project_token() -> laravel::Result<String> {
    fixtures::blob_store().await?;
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "web").await?;
    // A browser suite's usual threshold: a pixel a level or two apart counts as the same.
    let project_id = project.id;
    db::query!("UPDATE projects SET threshold = 0.1 WHERE id = {project_id}").update().await?;
    fixtures::project_token(&project).await
}

/// A finished CI build of these images (name, colour, tweak) on `branch` at `commit`.
async fn build(
    app: &Application,
    token: &str,
    branch: &str,
    commit: &str,
    parents: &[&str],
    files: &[(&str, [u8; 3], u8)],
) -> Build {
    build_for(
        app,
        token,
        branch,
        commit,
        parents,
        files,
        Sent { pr: (branch != "main").then_some(1), ..Sent::default() },
    )
    .await
}

/// How a build is sent: for pull request `pr` (`None`: a push build), with the snapshots named in `unstable` marked
/// unstable as `visualci test --runs N` sends them.
#[derive(Default)]
struct Sent<'a> {
    pr: Option<i32>,
    unstable: &'a [&'a str],
    /// Meta sent with the snapshots named, as a test client sends it.
    meta: &'a [(&'a str, serde_json::Value)],
}

/// [`build`], sent as [`Sent`] says.
async fn build_for(
    app: &Application,
    token: &str,
    branch: &str,
    commit: &str,
    parents: &[&str],
    files: &[(&str, [u8; 3], u8)],
    sent: Sent<'_>,
) -> Build {
    let Sent { pr, unstable, meta } = sent;
    let auth = format!("Bearer {token}");
    let mut body = json!({ "commit": commit, "branch": branch, "parent_commits": parents });
    if branch != "main" {
        body["base_branch"] = json!("main");
    }
    if let Some(pr) = pr {
        body["pr_number"] = json!(pr);
    }
    let created = app.post("/api/v1/builds").header("authorization", &auth).json(body).await;
    created.assert_ok();
    let id = created.json()["id"].as_str().unwrap().to_string();
    let mut list = Vec::new();
    let mut bodies = Vec::new();
    for (name, rgb, tweak) in files {
        let bytes = png(*rgb, *tweak);
        let mut item = json!({
            "name": name, "kind": "image", "sha256": visualci_core::sha256_hex(&bytes), "size": bytes.len(),
            "content_type": "image/png", "fingerprint": visualci_core::image_hash::fingerprint_bytes(&bytes).unwrap(),
            "unstable": unstable.contains(name),
        });
        if let Some((_, m)) = meta.iter().find(|(n, _)| n == name) {
            item["meta"] = m.clone();
        }
        list.push(item);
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

async fn flaky(build: &Build) -> Vec<String> {
    let mut names: Vec<String> = flaky::flaky_in(build).await.unwrap().into_iter().map(|(name, _)| name).collect();
    names.sort();
    names
}

async fn state(build: &Build, name: &str) -> String {
    app::domain::snapshots::of_build(build.id).await.unwrap().into_iter().find(|s| s.name == name).unwrap().state
}

/// DocSpring's main ran one commit more than once: a screenshot came out the same as the baseline on one run and
/// changed on another. Two builds of a commit are enough.
#[laravel::test]
async fn a_commit_that_gave_other_content_on_another_run_is_flaky(app: Application) -> laravel::Result<()> {
    Box::pin(same_commit(app)).await
}

async fn same_commit(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    build(&app, &token, "main", "m1", &[], &[("web/a", RED, 0), ("web/b", BLUE, 0)]).await;
    let first = build(&app, &token, "main", "m2", &["m1"], &[("web/a", RED, 1), ("web/b", GREEN, 0)]).await;
    assert_eq!(state(&first, "web/a").await, "unchanged");
    assert_eq!(flaky(&first).await, Vec::<String>::new(), "one run says nothing");
    // Three builds: too few for a flip (A, B, A, B), but the commit's two runs disagree.
    let again = build(&app, &token, "main", "m2", &["m1"], &[("web/a", GREEN, 0), ("web/b", GREEN, 0)]).await;
    assert_eq!(state(&again, "web/a").await, "changed");
    assert_eq!(flaky(&again).await, ["web/a"], "web/b came out the same on both runs");
    Ok(())
}

/// A screenshot that's the baseline give or take a pixel on one run, and changed on the next: no two files are the
/// same, but the versions repeat.
#[laravel::test]
async fn runs_a_few_pixels_apart_count_as_the_same_version(app: Application) -> laravel::Result<()> {
    Box::pin(near_identical(app)).await
}

async fn near_identical(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    build(&app, &token, "main", "m1", &[], &[("web/a", RED, 0), ("web/steady", RED, 0)]).await;
    let runs = [(RED, 1), (GREEN, 0), (RED, 2), (GREEN, 1)];
    let mut last = None;
    for (i, (rgb, tweak)) in runs.into_iter().enumerate() {
        let commit = format!("f{i}");
        let b =
            build(&app, &token, "feature", &commit, &["m1"], &[("web/a", rgb, tweak), ("web/steady", GREEN, 0)]).await;
        last = Some(b);
    }
    let last = last.unwrap();
    assert_eq!(state(&last, "web/steady").await, "changed");
    assert_eq!(flaky(&last).await, ["web/a"], "web/steady changed once and stayed");
    Ok(())
}

/// A pull request's first build of a screenshot that keeps flipping on the default branch.
#[laravel::test]
async fn a_flip_on_the_default_branch_marks_a_new_branchs_change(app: Application) -> laravel::Result<()> {
    Box::pin(default_branch(app)).await
}

async fn default_branch(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    let runs = [(RED, 0), (GREEN, 0), (RED, 1), (GREEN, 1)];
    let mut parents: Vec<String> = Vec::new();
    for (i, (rgb, tweak)) in runs.into_iter().enumerate() {
        let commit = format!("m{i}");
        let p: Vec<&str> = parents.iter().map(String::as_str).collect();
        build(&app, &token, "main", &commit, &p, &[("web/a", rgb, tweak), ("web/b", RED, 0)]).await;
        parents.insert(0, commit);
    }
    let p: Vec<&str> = parents.iter().map(String::as_str).collect();
    let pr = build(&app, &token, "feature", "f1", &p, &[("web/a", GREEN, 0), ("web/b", BLUE, 0)]).await;
    assert_eq!((state(&pr, "web/a").await, state(&pr, "web/b").await), ("changed".into(), "changed".into()));
    assert_eq!(flaky(&pr).await, ["web/a"], "web/b's change is the branch's own");
    // sc-12728: the check says how to find out
    let line = app::domain::unstable::recapture(&pr).await?.unwrap_or_default();
    assert!(line.starts_with("1 change may be flaky. Re-run this job on the same commit to find out"), "{line}");
    Ok(())
}

/// Production, 6 Dec 2026: the changelog screenshots changed with almost every merge to main, and once came back to an
/// earlier version when a change was reverted. A pull request that added a changelog entry was told its change looked
/// flaky. Content that keeps changing, or that an approved baseline brings back, is just changing.
#[laravel::test]
async fn a_page_that_keeps_changing_or_is_reverted_isnt_flaky(app: Application) -> laravel::Result<()> {
    Box::pin(changing_not_flaky(app)).await
}

async fn changing_not_flaky(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    // Every build on main is approved, so each is the next one's baseline. web/grows is a new version every time
    // (A, B, C, D, E); web/reverted changes three times, then a fourth change is reverted (A, B, C, D, C), as main's
    // changelog did.
    let runs = [(RED, RED), (GREEN, GREEN), (BLUE, BLUE), (YELLOW, YELLOW), (CYAN, BLUE)];
    let mut parents: Vec<String> = Vec::new();
    for (i, (grows, reverted)) in runs.into_iter().enumerate() {
        let commit = format!("m{i}");
        let p: Vec<&str> = parents.iter().map(String::as_str).collect();
        let b =
            build(&app, &token, "main", &commit, &p, &[("web/grows", grows, 0), ("web/reverted", reverted, 0)]).await;
        if i > 0 {
            app::domain::reviews::review(b, None, &app::domain::reviews::Via::default(), "approve", None, None)
                .await?
                .unwrap();
        }
        parents.insert(0, commit);
    }
    let p: Vec<&str> = parents.iter().map(String::as_str).collect();
    let pr = build(&app, &token, "feature", "f1", &p, &[("web/grows", RED, 0), ("web/reverted", MAGENTA, 0)]).await;
    for name in ["web/grows", "web/reverted"] {
        assert_eq!(state(&pr, name).await, "changed", "{name}");
    }
    assert_eq!(flaky(&pr).await, Vec::<String>::new());

    // On the branch, against the same baseline, web/reverted comes back to a version it had (B, C, B): flaky.
    let again = build(&app, &token, "feature", "f2", &p, &[("web/grows", RED, 0), ("web/reverted", GREEN, 0)]).await;
    assert_eq!(flaky(&again).await, Vec::<String>::new(), "B, C: no version has come back yet");
    let back = build(&app, &token, "feature", "f3", &p, &[("web/grows", RED, 0), ("web/reverted", MAGENTA, 0)]).await;
    assert_eq!(flaky(&back).await, ["web/reverted"], "web/grows stayed the same on the branch");
    Ok(())
}

/// Chakra UI, 6 Dec 2026: a switch ran A on main, B (approved), then A on a pull request. That reads like a revert, so
/// it isn't flaky, and it may be one; either way the change gets the other hint: the same as build #1.
#[laravel::test]
async fn a_change_back_to_an_earlier_builds_content_says_which_build(app: Application) -> laravel::Result<()> {
    Box::pin(same_as_earlier(app)).await
}

async fn same_as_earlier(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    build(&app, &token, "main", "m1", &[], &[("web/switch", RED, 0), ("web/other", BLUE, 0), ("web/same", CYAN, 0)])
        .await;
    // Run again: the same content, a second build that had it, and the newest one named.
    let first = build(
        &app,
        &token,
        "main",
        "m1",
        &[],
        &[("web/switch", RED, 0), ("web/other", BLUE, 0), ("web/same", CYAN, 0)],
    )
    .await;
    let second = build(
        &app,
        &token,
        "main",
        "m2",
        &["m1"],
        &[("web/switch", GREEN, 0), ("web/other", BLUE, 0), ("web/same", CYAN, 0)],
    )
    .await;
    app::domain::reviews::review(second, None, &app::domain::reviews::Via::default(), "approve", None, None)
        .await?
        .unwrap();
    let files = [("web/switch", RED, 0), ("web/other", YELLOW, 0), ("web/same", CYAN, 0)];
    let pr = build(&app, &token, "feature", "f1", &["m2"], &files).await;
    let hints = flaky::hints(&pr).await?;
    assert!(hints.flaky.is_empty(), "{:?}", hints.flaky);
    let same: Vec<(String, i32)> = hints.same_as.iter().map(|((name, _), n)| (name.clone(), *n)).collect();
    assert_eq!(same, [("web/switch".to_string(), first.number)], "web/other's content is new");

    // As the build page and the MCP tools show it: nothing on a change with new content or on an unchanged snapshot,
    // and get_snapshot's answer for one snapshot is the build page's.
    for s in app::domain::snapshots::of_build(pr.id).await? {
        let mut shown = json!({});
        flaky::show(&hints, &s, &mut shown);
        let expected = if s.name == "web/switch" { json!({ "same_as_build": first.number }) } else { json!({}) };
        assert_eq!(shown, expected, "{}", s.name);
        let one = flaky::hints_of(&pr, Some(&s)).await?;
        let mut alone = json!({});
        flaky::show(&one, &s, &mut alone);
        assert_eq!(alone, expected, "{} alone", s.name);
    }
    assert_eq!(state(&pr, "web/same").await, "unchanged");

    // The pull request's change run again, unapproved: the same content as its last build, which names nothing.
    let again = build(&app, &token, "feature", "f2", &["f1"], &files).await;
    let hints = flaky::hints(&again).await?;
    let same: Vec<(String, i32)> = hints.same_as.iter().map(|((name, _), n)| (name.clone(), *n)).collect();
    assert_eq!(same, [("web/switch".to_string(), first.number)], "web/other stayed the same: no revert");
    Ok(())
}

/// Production, 6 Dec 2026: a group sourced by hundreds of later builds made the flaky query join one row for each of
/// those builds (the `effective_snapshots` view repeats the source snapshot's id), and the build page ran out of
/// memory. A snapshot's version is read once a build, however many builds source its baseline's group.
#[laravel::test]
async fn a_baseline_sourced_by_many_builds_is_read_once_a_build(app: Application) -> laravel::Result<()> {
    Box::pin(sourced_many_times(app)).await
}

async fn sourced_many_times(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    let files = [("stable/a", RED, 0), ("moving/a", RED, 0)];
    let first = build(&app, &token, "main", "m0", &[], &files).await;
    let mut parent = "m0".to_string();
    // Builds that change only moving/: each one sources the stable/ group from the first build.
    let mut ids = vec![first.id];
    for i in 1..=12 {
        let commit = format!("m{i}");
        let rgb = if i % 2 == 0 { RED } else { BLUE };
        let b = build(&app, &token, "main", &commit, &[&parent], &[("stable/a", RED, 0), ("moving/a", rgb, 0)]).await;
        ids.push(b.id);
        parent = commit;
    }
    // Now stable/a changes: its baseline is the first build's row, which every later build sources.
    let changed = build(&app, &token, "main", "m13", &[&parent], &[("stable/a", GREEN, 0), ("moving/a", RED, 0)]).await;
    assert_eq!(state(&changed, "stable/a").await, "changed");
    ids.push(changed.id);
    let changed_id = changed.id;
    let repeats: i64 = db::query!(
        "SELECT COUNT(*) FROM effective_snapshots WHERE id = \
           (SELECT base_snapshot_id FROM snapshots WHERE build_id = {changed_id} AND name = 'stable/a')"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert!(repeats >= 5, "the view repeats the baseline's id for each build that sources it: {repeats}");
    let keys = std::collections::HashSet::from([("stable/a".to_string(), "image".to_string())]);
    let platform: String = db::query!("SELECT platform FROM snapshots WHERE name = 'stable/a' LIMIT 1")
        .scalar()
        .await?
        .unwrap_or_default();
    let keys: std::collections::HashSet<(String, String)> =
        keys.into_iter().map(|(n, _)| (n, platform.clone())).collect();
    let history = flaky::versions_in(&ids, &keys).await?;
    let seen = &history[&("stable/a".to_string(), platform)];
    let builds: Vec<i64> = seen.iter().map(|s| s.build).collect();
    assert_eq!(builds, ids, "one row a build");
    Ok(())
}

/// Production, 6 Dec 2026: a pull request's first build had 3 changes, and its comment said "90 changed since #3". The
/// other 87 were a pixel or two from main's versions: other files, well within the threshold, so the build found them
/// unchanged. What a pull request changes is what its builds found changed, not every file that differs.
#[laravel::test]
async fn a_pull_requests_changes_leave_out_files_within_the_threshold(app: Application) -> laravel::Result<()> {
    Box::pin(changeset_within_threshold(app)).await
}

async fn changeset_within_threshold(app: Application) -> laravel::Result<()> {
    use app::domain::changeset::{Target, changeset};
    let token = project_token().await?;
    let files = [("web/a", RED, 0), ("web/b", BLUE, 0), ("web/c", CYAN, 0), ("web/m", RED, 0)];
    let main = build(&app, &token, "main", "m1", &[], &files).await;
    let project = app::models::Project::find(main.project_id).await?.unwrap();
    // web/m's top-left corner is masked: a change only there leaves it unchanged, as within the threshold does.
    let rules = serde_json::json!([{ "snapshots": "web/m", "rects": [{ "x": 0, "y": 0, "width": 4, "height": 4 }] }]);
    let project_id = project.id;
    db::query!("UPDATE projects SET ignore_rules = {rules} WHERE id = {project_id}").update().await?;
    let changed = |suites: Vec<app::domain::changeset::Suite>| -> Vec<String> {
        suites[0].entries.iter().map(|e| format!("{} {} {}", e.name, e.change, e.review)).collect()
    };
    // web/a is a pixel off main's (unchanged); web/b and web/c are other colours (changed), and web/c's page is accepted
    // as a variant, which makes it unchanged in its build: still a change the pull request makes.
    let files = [("web/a", RED, 1), ("web/b", GREEN, 0), ("web/c", YELLOW, 0), ("web/m", RED, 200)];
    let first = build(&app, &token, "feature", "f1", &["m1"], &files).await;
    assert_eq!(state(&first, "web/a").await, "unchanged");
    assert_eq!(state(&first, "web/m").await, "unchanged");
    let c = app::domain::snapshots::of_build(first.id).await?.into_iter().find(|s| s.name == "web/c").unwrap();
    app::domain::reviews::page_action(c, first.clone(), first.project_id, 0, "variant", None, None).await?.unwrap();
    assert_eq!(state(&first, "web/c").await, "unchanged");
    let first = app::models::Build::find(first.id).await?.unwrap();
    assert_eq!(
        changed(changeset(&project, &Target::Pr(1)).await?),
        ["web/b changed pending", "web/c changed approved"]
    );

    // Approved, and run again: the newest build finds web/b unchanged against the PR's approval, and it's still a
    // change the PR makes; web/a still isn't.
    app::domain::reviews::review(first, None, &app::domain::reviews::Via::default(), "approve", None, None)
        .await?
        .unwrap();
    let files = [("web/a", RED, 2), ("web/b", GREEN, 0), ("web/c", YELLOW, 0), ("web/m", RED, 200)];
    let second = build(&app, &token, "feature", "f2", &["f1"], &files).await;
    assert_eq!(state(&second, "web/b").await, "unchanged");
    assert_eq!(
        changed(changeset(&project, &Target::Pr(1)).await?),
        ["web/b changed approved", "web/c changed approved"]
    );

    Ok(())
}

/// Production, 6 Dec 2026 (a fork's pull request): main's first build had a page as A and its second as B, a pixel
/// apart, which it found the same. The pull request's build came out as A again: exactly main's approved image, so
/// the build matched it as a variant and found it unchanged, and its comment still counted it as a change ("4 changed
/// since #2" for a build of 2). A version main already counts as its own isn't a change the pull request makes.
#[laravel::test]
async fn a_pull_request_matching_an_earlier_main_version_changes_nothing(app: Application) -> laravel::Result<()> {
    Box::pin(changeset_earlier_main_version(app)).await
}

async fn changeset_earlier_main_version(app: Application) -> laravel::Result<()> {
    use app::domain::changeset::{Target, changeset};
    let token = project_token().await?;
    let first = build(&app, &token, "main", "m1", &[], &[("web/a", RED, 0), ("web/b", BLUE, 0)]).await;
    let project = app::models::Project::find(first.project_id).await?.unwrap();
    let second = build(&app, &token, "main", "m2", &["m1"], &[("web/a", RED, 1), ("web/b", BLUE, 0)]).await;
    assert_eq!(state(&second, "web/a").await, "unchanged");
    let pr = build(&app, &token, "feature", "f1", &["m2"], &[("web/a", RED, 0), ("web/b", GREEN, 0)]).await;
    assert_eq!(state(&pr, "web/a").await, "unchanged");
    // Unchanged because main approved exactly this image: its page is matched as a variant, not within the threshold.
    let a = app::domain::snapshots::of_build(pr.id).await?.into_iter().find(|s| s.name == "web/a").unwrap().id;
    let page: Option<String> = db::query!("SELECT state FROM snapshot_pages WHERE snapshot_id = {a}").scalar().await?;
    assert_eq!(page.as_deref(), Some("variant"));
    let names = |suites: Vec<app::domain::changeset::Suite>| -> Vec<String> {
        suites[0].entries.iter().map(|e| format!("{} {}", e.name, e.change)).collect()
    };
    assert_eq!(names(changeset(&project, &Target::Pr(1)).await?), ["web/b changed"]);
    Ok(())
}

/// sc-10572's review: main's m2 renders web/a a pixel off m1's, which it finds the same. The pull request, approved at
/// f1, merges main in, and its merge commit's build comes out as m1's web/a again. That build's own chain runs back
/// through f1 to m1, while the changeset's base is m2: the base's own chain meeting the head's makes it the same.
#[laravel::test]
async fn a_pull_request_matching_mains_older_version_after_merging_main_changes_nothing(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(changeset_base_chain(app)).await
}

async fn changeset_base_chain(app: Application) -> laravel::Result<()> {
    use app::domain::changeset::{Target, changeset};
    let token = project_token().await?;
    let m1 = build(&app, &token, "main", "m1", &[], &[("web/a", RED, 0), ("web/b", BLUE, 0)]).await;
    let project = app::models::Project::find(m1.project_id).await?.unwrap();
    let f1 = build(&app, &token, "feature", "f1", &["m1"], &[("web/a", RED, 0), ("web/b", GREEN, 0)]).await;
    app::domain::reviews::review(f1, None, &app::domain::reviews::Via::default(), "approve", None, None)
        .await?
        .unwrap();
    let m2 = build(&app, &token, "main", "m2", &["m1"], &[("web/a", RED, 1), ("web/b", BLUE, 0)]).await;
    assert_eq!(state(&m2, "web/a").await, "unchanged");
    let files = [("web/a", RED, 0), ("web/b", GREEN, 0)];
    let f2 = build(&app, &token, "feature", "f2", &["f1", "m2", "m1"], &files).await;
    assert_eq!(state(&f2, "web/a").await, "unchanged");
    let names = |suites: Vec<app::domain::changeset::Suite>| -> Vec<String> {
        suites[0].entries.iter().map(|e| format!("{} {}", e.name, e.change)).collect()
    };
    assert_eq!(names(changeset(&project, &Target::Pr(1)).await?), ["web/b changed"]);
    Ok(())
}

/// A workflow that runs on both push and pull_request: the push's build compares, and the pull request's build of the
/// same commit, sent the same snapshots, follows it (`reruns::follow`). The pull request's changeset is the push
/// build's change against main, before and after that build is approved, as for a pull request's own build.
#[laravel::test]
async fn a_pull_requests_build_that_follows_the_push_build_shows_its_changes(app: Application) -> laravel::Result<()> {
    Box::pin(changeset_follower(app)).await
}

async fn changeset_follower(app: Application) -> laravel::Result<()> {
    use app::domain::changeset::{Target, changeset};
    let token = project_token().await?;
    let main = build(&app, &token, "main", "m1", &[], &[("web/a", RED, 0), ("web/b", BLUE, 0)]).await;
    let project = app::models::Project::find(main.project_id).await?.unwrap();
    let files = [("web/a", RED, 0), ("web/b", GREEN, 0)];
    let push = build_for(&app, &token, "feature", "f1", &["m1"], &files, Sent::default()).await;
    let pr = build_for(&app, &token, "feature", "f1", &["m1"], &files, Sent { pr: Some(1), ..Sent::default() }).await;
    assert_eq!(pr.covered_by_build_id, Some(push.id), "the pull request's build follows the push's");
    let entries = |suites: Vec<app::domain::changeset::Suite>| -> (i32, Option<i32>, Vec<String>) {
        let s = &suites[0];
        (
            s.first_build,
            s.base_build,
            s.entries.iter().map(|e| format!("{} {} {}", e.name, e.change, e.review)).collect(),
        )
    };
    let (first, base, changes) = entries(changeset(&project, &Target::Pr(1)).await?);
    assert_eq!((first, base), (push.number, Some(main.number)));
    assert_eq!(changes, ["web/b changed pending"]);

    let push = app::models::Build::find(push.id).await?.unwrap();
    app::domain::reviews::review(push, None, &app::domain::reviews::Via::default(), "approve", None, None)
        .await?
        .unwrap();
    let (_, base, changes) = entries(changeset(&project, &Target::Pr(1)).await?);
    assert_eq!(base, Some(main.number), "still against main, not the approved push build");
    assert_eq!(changes, ["web/b changed approved"]);
    Ok(())
}

/// A snapshot's `unstable` in a build's own rows (sc-10697).
async fn unstable(build: &Build, name: &str) -> Option<String> {
    let id = build.id;
    db::query!("SELECT unstable FROM snapshots WHERE build_id = {id} AND name = {name}")
        .scalar()
        .await
        .unwrap()
        .flatten()
}

/// `visualci test --runs N` found a snapshot that came out differently between its runs, and says so as it sends it: it's
/// marked `runs`, shown with the snapshot, and the build's conclusion is what the comparison made it.
#[laravel::test]
async fn a_snapshot_the_clis_runs_found_unstable_is_marked(app: Application) -> laravel::Result<()> {
    Box::pin(marked_by_runs(app)).await
}

async fn marked_by_runs(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    build(&app, &token, "main", "m1", &[], &[("web/a", RED, 0), ("web/b", BLUE, 0)]).await;
    let files = [("web/a", GREEN, 0), ("web/b", BLUE, 0)];
    let b =
        build_for(&app, &token, "main", "m2", &["m1"], &files, Sent { unstable: &["web/a"], ..Sent::default() }).await;
    assert_eq!(unstable(&b, "web/a").await.as_deref(), Some("runs"));
    assert_eq!(unstable(&b, "web/b").await, None);
    assert_eq!(b.conclusion.as_deref(), Some("changes"), "unstable never changes the conclusion");
    let all = app::domain::snapshots::of_build(b.id).await?;
    let hints = flaky::hints(&b).await?;
    let mut shown = json!({});
    let web_a = all.iter().find(|s| s.name == "web/a").unwrap();
    flaky::show(&hints, web_a, &mut shown);
    assert_eq!(shown["unstable"], "runs");
    // The snapshot page, where people approve, shows it too.
    let project = app::models::Project::find_or_fail(b.project_id).await?;
    let org = app::models::Organization::find_or_fail(project.organization_id).await?;
    let email = format!("{}@example.com", laravel::str::uuid7());
    let owner = create!(User { pid: laravel::str::uuid7(), name: "owner", email: email, staff: false }).await?;
    fixtures::member(&org, &owner, "admin").await?;
    let path = format!("/api/ui/orgs/{}/projects/web/builds/{}/snapshots/{}", org.slug, b.number, web_a.pid);
    let ui = app.get(path).acting_as(&owner).await;
    ui.assert_ok();
    assert_eq!(ui.json()["snapshot"]["unstable"], "runs", "{}", ui.json());
    Ok(())
}

/// A commit built twice whose screenshot came out the same as the baseline once and changed the other time: the
/// snapshot is unstable in both builds. One that came out the same both times (a pixel apart counts as the same) isn't,
/// and a snapshot the CLI already marked keeps its own reason.
#[laravel::test]
async fn a_rerun_with_other_content_marks_both_builds(app: Application) -> laravel::Result<()> {
    Box::pin(marked_by_rerun(app)).await
}

async fn marked_by_rerun(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    let base = [("web/a", RED, 0), ("web/b", BLUE, 0), ("web/c", BLUE, 0)];
    build(&app, &token, "main", "m1", &[], &base).await;
    let first =
        build(&app, &token, "main", "m2", &["m1"], &[("web/a", RED, 1), ("web/b", BLUE, 1), ("web/c", RED, 0)]).await;
    assert_eq!(unstable(&first, "web/a").await, None, "one run says nothing");
    let files = [("web/a", GREEN, 0), ("web/b", BLUE, 2), ("web/c", GREEN, 0)];
    let again =
        build_for(&app, &token, "main", "m2", &["m1"], &files, Sent { unstable: &["web/c"], ..Sent::default() }).await;
    assert_eq!(unstable(&again, "web/a").await.as_deref(), Some("rerun"));
    assert_eq!(unstable(&first, "web/a").await.as_deref(), Some("rerun"), "the earlier build is marked too");
    assert_eq!((unstable(&first, "web/b").await, unstable(&again, "web/b").await), (None, None));
    assert_eq!(unstable(&again, "web/c").await.as_deref(), Some("runs"), "the CLI's own finding stays");
    assert_eq!(unstable(&first, "web/c").await.as_deref(), Some("rerun"));
    // sc-12728: the check says what to do about web/c (web/a is within the threshold there, so unchanged), and counts
    // nothing as only maybe flaky
    let line = app::domain::unstable::recapture(&first).await?.unwrap_or_default();
    assert!(line.starts_with("1 unstable change: it came out differently"), "{line}");
    assert!(!line.contains("may be flaky"), "{line}");
    Ok(())
}

/// sc-12728: a rerun whose screenshot showed a picture once and its flat placeholder the other time is likely an image
/// that hadn't loaded. Both builds' rows say so, with what to fix, in the hints get_build and get_snapshot show and in
/// the check's line. Two flat colours give no cause: the pixels don't say.
#[laravel::test]
async fn a_rerun_that_caught_an_image_before_it_loaded_says_so(app: Application) -> laravel::Result<()> {
    Box::pin(cause_of_rerun(app)).await
}

async fn cause_of_rerun(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    build(&app, &token, "main", "m1", &[], &[("web/a", GREY, 0), ("web/b", BLUE, 0)]).await;
    let first = build(&app, &token, "main", "m2", &["m1"], &[("web/a", PHOTO, 0), ("web/b", RED, 0)]).await;
    let again = build(&app, &token, "main", "m2", &["m1"], &[("web/a", GREY, 0), ("web/b", GREEN, 0)]).await;
    let cause = |build: &Build, name: &'static str| {
        let id = build.id;
        async move {
            db::query!("SELECT unstable_cause FROM snapshots WHERE build_id = {id} AND name = {name}")
                .scalar::<Option<String>>()
                .await
                .unwrap()
                .flatten()
        }
    };
    assert_eq!(cause(&first, "web/a").await.as_deref(), Some("image_not_loaded"));
    assert_eq!(cause(&again, "web/a").await.as_deref(), Some("image_not_loaded"), "both builds");
    assert_eq!(unstable(&first, "web/b").await.as_deref(), Some("rerun"));
    assert_eq!(cause(&first, "web/b").await, None, "two flat colours say nothing");
    let all = app::domain::snapshots::of_build(first.id).await?;
    let mut shown = json!({});
    flaky::show(&flaky::hints(&first).await?, all.iter().find(|s| s.name == "web/a").unwrap(), &mut shown);
    assert_eq!(shown["unstable_cause"], "image_not_loaded");
    assert!(shown["unstable_fix"].as_str().unwrap().starts_with("Likely an image that hadn't loaded"), "{shown}");
    let mut plain = json!({});
    flaky::show(&flaky::hints(&first).await?, all.iter().find(|s| s.name == "web/b").unwrap(), &mut plain);
    assert!(plain.get("unstable_cause").is_none() && plain.get("unstable_fix").is_none(), "{plain}");
    // The check's line: web/b has no cause, so the one cause is web/a's
    let line = app::domain::unstable::advice(first.id, false).await?.unwrap();
    assert!(line.starts_with("1 unstable change. Likely an image that hadn't loaded"), "{line}");
    assert_eq!(app::domain::unstable::advice(first.id, true).await?, None, "nothing was rejected as flaky");
    Ok(())
}

/// sc-11441: a variant ("Also accept this version") and an ignored diff ("Always ignore changes in these areas") were for ever: nothing
/// removed them. Removing one, in the project's settings or over MCP, makes the next build compare that page as
/// before: the accepted version and the ignored diff show as changes again. A read-only member sees the list and
/// can't remove; an id the project doesn't have is a 404. Builds already compared keep their result, and a branch whose
/// own builds carry the same images still matches them.
#[laravel::test]
async fn removing_a_variant_or_an_ignored_diff_undoes_it_for_later_builds(app: Application) -> laravel::Result<()> {
    Box::pin(page_exceptions_undo(app)).await
}

async fn page_exceptions_undo(app: Application) -> laravel::Result<()> {
    use app::domain::page_exceptions::{Kind, list, remove};
    let token = project_token().await?;
    let main = build(&app, &token, "main", "m1", &[], &[("web/a", RED, 0), ("web/b", BLUE, 0)]).await;
    let project = app::models::Project::find(main.project_id).await?.unwrap();
    let files = [("web/a", GREEN, 0), ("web/b", YELLOW, 0)];
    let first = build(&app, &token, "feature", "f1", &["m1"], &files).await;
    let snaps = app::domain::snapshots::of_build(first.id).await?;
    let (a, b) = (snaps.iter().find(|s| s.name == "web/a").unwrap(), snaps.iter().find(|s| s.name == "web/b").unwrap());
    app::domain::reviews::page_action(a.clone(), first.clone(), project.id, 0, "variant", None, None).await?.unwrap();
    let first = app::models::Build::find(first.id).await?.unwrap();
    app::domain::reviews::page_action(b.clone(), first.clone(), project.id, 0, "ignore", None, None).await?.unwrap();
    let again = build(&app, &token, "feature", "f2", &["f1"], &files).await;
    assert_eq!((state(&again, "web/a").await, state(&again, "web/b").await), ("unchanged".into(), "unchanged".into()));

    let kept = list(project.id, None).await?;
    let (variant, ignored) = (kept["variants"][0]["id"].as_i64().unwrap(), kept["ignored"][0]["id"].as_i64().unwrap());
    assert_eq!((kept["variants"][0]["name"].as_str(), kept["variants"][0]["page"].as_i64()), (Some("web/a"), Some(1)));
    assert_eq!(kept["ignored"][0]["name"], "web/b");
    // Each row links to the page it was made on (sc-11457).
    let made_on = json!({ "build": first.number, "snapshot": a.pid.to_string() });
    assert_eq!(kept["variants"][0]["made_on"], made_on);
    assert_eq!(kept["ignored"][0]["made_on"]["snapshot"], b.pid.to_string());
    // Images, so the list names no page (a PDF's page is named, page 1 too)
    assert_eq!((&kept["variants"][0]["document"], &kept["ignored"][0]["document"]), (&json!(false), &json!(false)));

    // Over the web app: a read-only member reads the list and can't remove; a member removes the variant; an id from
    // another project, or one already removed, is a 404.
    let org = app::models::Organization::find(project.organization_id).await?.unwrap();
    let (reader, member) = (person("reader").await?, person("member").await?);
    fixtures::member(&org, &reader, "read").await?;
    fixtures::member(&org, &member, "member").await?;
    let base = format!("/api/ui/orgs/{}/projects/{}/page-exceptions", org.slug, project.slug);
    let r = app.get(&base).acting_as(&reader).await;
    r.assert_status(200);
    assert_eq!(r.json()["ignored"][0]["id"], ignored);
    let del = |user: &app::models::User, path: String| {
        app.delete(format!("{base}/{path}")).acting_as(user).header("sec-fetch-site", "same-origin")
    };
    del(&reader, format!("variant/{variant}")).await.assert_status(403);
    del(&member, format!("ignore/{}", ignored + 1_000_000)).await.assert_status(404);
    del(&member, format!("other/{variant}")).await.assert_status(404);
    let removed = del(&member, format!("variant/{variant}")).await;
    removed.assert_status(200);
    del(&member, format!("variant/{variant}")).await.assert_status(404);

    // The toast's Undo puts it back as it was, with the same permission as removing it (sc-11457). A sealed copy for
    // the other kind, or one altered, is refused; putting back a row that's back already does nothing.
    let undo = removed.json()["undo"].as_str().unwrap().to_string();
    let restore = |user: &app::models::User, kind: &str, undo: &str| {
        app.post(format!("{base}/{kind}/restore"))
            .acting_as(user)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "undo": undo }))
    };
    restore(&reader, "variant", &undo).await.assert_status(403);
    restore(&member, "ignore", &undo).await.assert_status(400);
    restore(&member, "variant", &format!("{undo}x")).await.assert_status(400);
    restore(&member, "variant", &undo).await.assert_status(200);
    restore(&member, "variant", &undo).await.assert_status(200);
    let back = list(project.id, None).await?;
    assert_eq!(back["variants"].as_array().map(Vec::len), Some(1));
    assert_eq!((back["variants"][0]["id"].as_i64(), &back["variants"][0]["made_on"]), (Some(variant), &made_on));
    assert_eq!(back["variants"][0]["added_at"], kept["variants"][0]["added_at"]);
    assert!(remove(project.id, Kind::Variant, variant).await?.is_some());
    assert!(remove(project.id, Kind::Ignore, ignored).await?.is_some());

    // A build compared with main again (another branch: the feature branch's own builds now match each other).
    let third = build(&app, &token, "other", "o1", &["m1"], &files).await;
    assert_eq!((state(&third, "web/a").await, state(&third, "web/b").await), ("changed".into(), "changed".into()));
    assert_eq!(list(project.id, None).await?, json!({ "variants": [], "ignored": [] }));
    Ok(())
}

/// An ignored change belongs to the page it was made on (Nathan, 9 Dec 2026): it matched every page of a snapshot, so
/// ignoring an area on a PDF's page 1 also ignored the same areas changing on page 2. The change keeps its page and
/// the diff it was made from: the settings list shows its image and areas, and the ignored page says who ignored it,
/// with the id that removes it.
#[laravel::test]
async fn an_ignored_change_matches_only_its_own_page(app: Application) -> laravel::Result<()> {
    Box::pin(ignored_change_page(app)).await
}

async fn ignored_change_page(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    let main = build(&app, &token, "main", "m1", &[], &[("web/b", BLUE, 0)]).await;
    let project = app::models::Project::find(main.project_id).await?.unwrap();
    let files = [("web/b", YELLOW, 0)];
    let first = build(&app, &token, "feature", "f1", &["m1"], &files).await;
    let b = app::domain::snapshots::of_build(first.id).await?.into_iter().find(|s| s.name == "web/b").unwrap();
    let who = person("ignorer").await?;
    app::domain::reviews::page_action(b.clone(), first.clone(), project.id, 0, "ignore", Some(who.id), None)
        .await?
        .unwrap();

    // The list has the page, its areas and the image's size to box them on.
    let store = app::storage::BlobStore::current().await?;
    let kept = app::domain::page_exceptions::list(project.id, Some(&store)).await?;
    let ignored = &kept["ignored"][0];
    assert_eq!(ignored["page"], 1);
    assert!(ignored["image_url"].is_string(), "the page it was ignored on: {ignored}");
    assert_eq!(ignored["image_size"], json!([200, 150]));
    assert!(!ignored["regions"].as_array().unwrap().is_empty(), "the areas it ignores: {ignored}");

    // The ignored page says who ignored it, with the id that removes it.
    let detail = app::domain::detail::review_detail(&b, &store, 3).await?;
    let by = detail.pages[0].ignored_by.clone().expect("who ignored it");
    assert_eq!((by["id"].clone(), by["added_by"].clone()), (ignored["id"].clone(), json!("ignorer")));

    // The same areas changing on another page aren't ignored: moved to page 2, the change no longer matches page 1.
    let again = build(&app, &token, "feature", "f2", &["f1"], &files).await;
    assert_eq!(state(&again, "web/b").await, "unchanged");
    db::query!("UPDATE ignored_changes SET page_index = 1").update().await?;
    let other = build(&app, &token, "other", "o1", &["m1"], &files).await;
    assert_eq!(state(&other, "web/b").await, "changed");

    // The toast's Undo: ignoring the page in that build and undoing it leaves the page, and the build, waiting for
    // review again, and takes away only the change it added.
    let snap = app::domain::snapshots::of_build(other.id).await?.into_iter().find(|s| s.name == "web/b").unwrap();
    let other =
        app::domain::reviews::page_action(snap.clone(), other, project.id, 0, "ignore", None, None).await?.unwrap();
    assert_eq!(state(&other, "web/b").await, "ignored");
    let undone = app::domain::page_undo::undo(snap.clone(), other, project.id, 0, "ignore").await?.unwrap();
    assert_eq!(state(&undone, "web/b").await, "changed");
    assert_eq!(app::domain::page_exceptions::list(project.id, None).await?["ignored"].as_array().unwrap().len(), 1);
    let again = app::domain::page_undo::undo(snap, undone, project.id, 0, "ignore").await?;
    assert_eq!(again.err().as_deref(), Some("the page isn't ignored"));
    Ok(())
}

/// VISUALCI-PROD-SERVER-V: the same change in two builds, accepted or ignored in the first, failed with a 500 in the
/// second (the project keeps one variant per image and one ignored change per diff). Now the second keeps the first's
/// row and marks its own page; two clicks at once do the same. Undo in the second build puts its page back and leaves
/// the first build's row, which it didn't add.
#[laravel::test]
async fn the_same_change_accepted_or_ignored_twice_keeps_one_row(app: Application) -> laravel::Result<()> {
    Box::pin(page_action_twice(app)).await
}

async fn page_action_twice(app: Application) -> laravel::Result<()> {
    use app::domain::{page_exceptions::list, page_undo::undo, reviews::page_action};
    let token = project_token().await?;
    let main = build(&app, &token, "main", "m1", &[], &[("web/a", RED, 0), ("web/b", BLUE, 0)]).await;
    let project = main.project_id;
    let files = [("web/a", GREEN, 0), ("web/b", YELLOW, 0)];
    let builds = [
        build(&app, &token, "one", "o1", &["m1"], &files).await,
        build(&app, &token, "two", "t1", &["m1"], &files).await,
        build(&app, &token, "three", "h1", &["m1"], &files).await,
    ];
    let snap = |b: &Build, name: &'static str| {
        let id = b.id;
        async move { app::domain::snapshots::of_build(id).await.unwrap().into_iter().find(|s| s.name == name).unwrap() }
    };
    for b in &builds[..2] {
        let b = page_action(snap(b, "web/a").await, b.clone(), project, 0, "variant", None, None).await?.unwrap();
        page_action(snap(&b, "web/b").await, b.clone(), project, 0, "ignore", None, None).await?.unwrap();
        assert_eq!((state(&b, "web/a").await, state(&b, "web/b").await), ("unchanged".into(), "ignored".into()));
    }
    // Two clicks at once on the third build: neither fails.
    let third = &builds[2];
    let (a, b) = (snap(third, "web/a").await, snap(third, "web/b").await);
    let (x, y) = tokio::join!(
        page_action(a.clone(), third.clone(), project, 0, "variant", None, None),
        page_action(a, third.clone(), project, 0, "variant", None, None),
    );
    let (v, w) = tokio::join!(
        page_action(b.clone(), third.clone(), project, 0, "ignore", None, None),
        page_action(b, third.clone(), project, 0, "ignore", None, None),
    );
    for r in [x, y, v, w] {
        r?.ok();
    }
    let kept = list(project, None).await?;
    let one = |k: &str| kept[k].as_array().map(Vec::len);
    assert_eq!((one("variants"), one("ignored")), (Some(1), Some(1)), "{kept}");

    // Undo in the second build: its pages wait for review again, and the first build's rows stay.
    let second = &builds[1];
    let second = undo(snap(second, "web/a").await, second.clone(), project, 0, "variant").await?.unwrap();
    let second = undo(snap(&second, "web/b").await, second, project, 0, "ignore").await?.unwrap();
    assert_eq!((state(&second, "web/a").await, state(&second, "web/b").await), ("changed".into(), "changed".into()));
    assert_eq!(list(project, None).await?, kept);
    Ok(())
}

async fn person(login: &str) -> laravel::Result<app::models::User> {
    let email = format!("{login}@example.com");
    laravel::model::create!(app::models::User { pid: laravel::str::uuid7(), name: login, email: email, staff: false })
        .await
}

/// sc-12728: a test client took screenshots until two in a row matched. One that never settled is marked unstable
/// (`capture`), so it's reviewed like any change; one that settled late is no change of its own, and get_build counts it.
#[laravel::test]
async fn captures_that_never_settled_are_unstable_and_late_ones_are_counted(app: Application) -> laravel::Result<()> {
    Box::pin(client_captures(app)).await
}

async fn client_captures(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    build(&app, &token, "main", "m1", &[], &[("web/a", RED, 0), ("web/b", BLUE, 0), ("web/c", BLUE, 0)]).await;
    let meta = [("web/a", json!({ "unsettled_after_captures": 5 })), ("web/b", json!({ "settled_after_captures": 3 }))];
    let files = [("web/a", GREEN, 0), ("web/b", BLUE, 0), ("web/c", BLUE, 0)];
    let b = build_for(&app, &token, "main", "m2", &["m1"], &files, Sent { meta: &meta, ..Sent::default() }).await;
    assert_eq!(unstable(&b, "web/a").await.as_deref(), Some("capture"));
    assert_eq!((unstable(&b, "web/b").await, unstable(&b, "web/c").await), (None, None));
    assert_eq!(b.conclusion.as_deref(), Some("changes"), "web/a is still a change to review");
    assert_eq!(app::domain::unstable::settled_late(b.id).await?, 1);
    Ok(())
}

/// fleetlayer, 7 to 10 Dec 2026: a screenshot rendered one of two ways, and each pull request approved whichever came
/// up, so the baseline switched back and forth. One return to an approved version reads as a revert; once reviewers
/// have approved the two in turn twice over, it's a page switching between two versions, shown in place of the revert
/// and flaky hints, naming the build that last approved the version it went back to.
#[laravel::test]
async fn a_page_reviewers_approve_both_ways_in_turn_switches_between_two_versions(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(switching(app)).await
}

async fn switching(app: Application) -> laravel::Result<()> {
    let token = project_token().await?;
    let approve = |b: Build| async move {
        app::domain::reviews::review(b, None, &app::domain::reviews::Via::default(), "approve", None, None)
            .await
            .unwrap()
            .unwrap();
    };
    build(&app, &token, "main", "m1", &[], &[("web/switch", RED, 0), ("web/other", BLUE, 0)]).await;
    let green = build(&app, &token, "main", "m2", &["m1"], &[("web/switch", GREEN, 0), ("web/other", BLUE, 0)]).await;
    approve(green).await;
    let red = build(&app, &token, "main", "m3", &["m2"], &[("web/switch", RED, 0), ("web/other", BLUE, 0)]).await;
    let red_number = red.number;
    approve(red).await;

    // Green approved, then red: green once more is one return, which keeps the revert hint.
    let once = build(&app, &token, "one", "o1", &["m3"], &[("web/switch", GREEN, 0), ("web/other", BLUE, 0)]).await;
    let hints = flaky::hints(&once).await?;
    assert!(hints.switching.is_empty(), "{:?}", hints.switching);
    assert_eq!(hints.same_as.len(), 1, "{:?}", hints.same_as);

    let green = build(&app, &token, "main", "m4", &["m3"], &[("web/switch", GREEN, 0), ("web/other", BLUE, 0)]).await;
    approve(green).await;
    // Green, red, green approved in turn: red again switches back, named by the build that last approved red.
    let files = [("web/switch", RED, 0), ("web/other", YELLOW, 0)];
    let pr = build(&app, &token, "feature", "f1", &["m4"], &files).await;
    let hints = flaky::hints(&pr).await?;
    let switching: Vec<(String, i32)> = hints.switching.iter().map(|((n, _), b)| (n.clone(), *b)).collect();
    assert_eq!(switching, [("web/switch".to_string(), red_number)], "web/other's change is new content");
    assert!(hints.same_as.is_empty(), "never both hints: {:?}", hints.same_as);
    for s in app::domain::snapshots::of_build(pr.id).await? {
        let mut shown = json!({});
        flaky::show(&hints, &s, &mut shown);
        let expected = if s.name == "web/switch" { json!({ "flip_of_build": red_number }) } else { json!({}) };
        assert_eq!(shown, expected, "{}", s.name);
        // get_snapshot reads one snapshot's history alone, and says the same
        let mut alone = json!({});
        flaky::show(&flaky::hints_of(&pr, Some(&s)).await?, &s, &mut alone);
        assert_eq!(alone, expected, "{} alone", s.name);
    }
    Ok(())
}
