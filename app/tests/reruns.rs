//! Reruns of only the failed jobs (sc-9044): a CI build of a suite that was sent no snapshots, on a commit an earlier
//! build of that suite already compared, shows that build's result instead of failing as empty.

use app::domain::builds::EMPTY_BUILD;
use app::domain::reruns::{behind_warning, covered_warning, followed_in, twin_warning};
use app::models::{Build, Organization, Project};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn project_token() -> laravel::Result<String> {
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
    Ok(token)
}

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

/// Which CI run a build comes from: its suite, commit, branch and nonce (the workflow).
struct Run<'a> {
    name: &'a str,
    commit: &'a str,
    branch: &'a str,
    nonce: &'a str,
}

/// Create the run's build and send it these screenshots (uploading new files), without finalizing it. Returns its id.
async fn send(app: &Application, token: &str, run: &Run<'_>, shots: &[(&str, [u8; 3])]) -> String {
    send_with(app, token, run, shots, json!({})).await
}

/// [`send`], with more fields for the new build (`subset`, `environment`).
async fn send_with(app: &Application, token: &str, run: &Run<'_>, shots: &[(&str, [u8; 3])], extra: Value) -> String {
    let auth = format!("Bearer {token}");
    let mut params = json!({
        "commit": run.commit, "branch": run.branch, "parent_commits": ["c0"], "name": run.name, "nonce": run.nonce
    });
    for (key, value) in extra.as_object().into_iter().flatten() {
        params[key] = value.clone();
    }
    let build = app.post("/api/v1/builds").header("authorization", &auth).json(params).await;
    build.assert_ok();
    let id = build.json()["id"].as_str().unwrap().to_string();
    if shots.is_empty() {
        return id;
    }
    let mut files = Vec::new();
    let mut snapshots = Vec::new();
    for (name, rgb) in shots {
        let bytes = png(*rgb);
        let sha = visualci_core::sha256_hex(&bytes);
        let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
        snapshots.push(json!({
            "name": name, "kind": "image", "fingerprint": visualci_core::image_hash::fingerprint_rgba(&image),
            "sha256": sha, "size": bytes.len(), "content_type": "image/png"
        }));
        files.push(bytes);
    }
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": snapshots }))
        .await;
    registered.assert_ok();
    let client = reqwest::Client::new();
    for (answer, bytes) in registered.json()["snapshots"].as_array().unwrap().iter().zip(files) {
        if let Some(url) = answer["upload_url"].as_str() {
            let put = client.put(url).header("content-type", "image/png").body(bytes).send().await.expect("an upload");
            assert!(put.status().is_success(), "uploading: {}", put.status());
        }
    }
    id
}

async fn finalize(app: &Application, token: &str, id: &str, allow_empty: bool) -> Value {
    let done = app
        .post(format!("/api/v1/builds/{id}/finalize"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "allow_empty": allow_empty }))
        .await;
    done.assert_ok();
    done.json().clone()
}

async fn run(app: &Application, token: &str, run: &Run<'_>, shots: &[(&str, [u8; 3])]) -> Value {
    let id = send(app, token, run, shots).await;
    finalize(app, token, &id, false).await
}

/// The build as the API answers it now.
async fn fetch(app: &Application, token: &str, id: &Value) -> Value {
    let id = id.as_str().unwrap();
    let got = app.get(format!("/api/v1/builds/{id}")).header("authorization", format!("Bearer {token}")).await;
    got.assert_ok();
    got.json().clone()
}

async fn build(number: i64) -> laravel::Result<Build> {
    let number = i32::try_from(number).unwrap();
    Ok(Build::query().filter(Build::number.eq(number)).first().await?.expect("the build"))
}

/// The build's check: status, conclusion, title.
async fn check(number: i64) -> laravel::Result<(String, Option<String>, String)> {
    let build = build(number).await?;
    let project = Project::find_or_fail(build.project_id).await?;
    let org = Organization::find_or_fail(project.organization_id).await?;
    let check = app::forge::checks::check_for(&build, &project, &org).await?;
    assert_eq!(check.name, app::forge::checks::check_name(&build.name));
    Ok((check.status, check.conclusion, check.title))
}

fn warnings(build: &Value) -> Vec<String> {
    serde_json::from_value(build["warnings"].clone()).unwrap_or_default()
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

#[laravel::test]
async fn an_empty_rerun_shows_the_result_of_the_build_that_covers_its_commit(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |nonce| Run { name: "pdf", commit: "c1", branch: "main", nonce };

    // #1: the first workflow's pdf suite (the default branch's first build: approved on its own).
    let first = run(&app, &token, &pdf("workflow-1-pdf"), &[("invoice.png", RED)]).await;
    assert_eq!(first["state"], "completed", "{first}");
    assert_eq!(first["passed"], true, "{first}");

    // #2: the rerun of the failed jobs sends the pdf suite nothing.
    let rerun = run(&app, &token, &pdf("workflow-2-pdf"), &[]).await;
    assert_eq!(rerun["number"], 2);
    assert_eq!(
        (&rerun["state"], &rerun["conclusion"], &rerun["review_state"], &rerun["passed"], &rerun["error"]),
        (&first["state"], &first["conclusion"], &first["review_state"], &json!(true), &Value::Null),
        "{rerun}"
    );
    assert!(warnings(&rerun).contains(&covered_warning(1)), "{rerun}");
    assert_eq!(build(2).await?.covered_by_build_id, Some(build(1).await?.id));
    // No snapshot rows of its own: nothing counts as removed.
    assert!(app::domain::snapshots::of_build(build(2).await?.id).await?.is_empty());

    let (status, conclusion, title) = check(2).await?;
    assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("success")), "{title}");
    assert!(title.ends_with("(build #1)"), "{title}");
    assert_eq!(check(1).await?.1, conclusion);

    // A second rerun follows #1 too, not #2.
    let again = run(&app, &token, &pdf("workflow-3-pdf"), &[]).await;
    assert_eq!(again["passed"], true, "{again}");
    assert!(warnings(&again).contains(&covered_warning(1)), "{again}");

    // --allow-empty doesn't change it: the earlier build's result is the better answer for this commit.
    let id = send(&app, &token, &pdf("workflow-4-pdf"), &[]).await;
    let allowed = finalize(&app, &token, &id, true).await;
    assert!(warnings(&allowed).contains(&covered_warning(1)), "{allowed}");
    assert_eq!(allowed["conclusion"], first["conclusion"], "{allowed}");
    Ok(())
}

/// An empty rerun sent a looser visualci.yml than the build that covers its commit doesn't follow it: that build's
/// approval says nothing about those settings (sc-11034).
#[laravel::test]
async fn an_empty_rerun_with_another_visualci_yml_doesnt_follow_the_build_of_its_commit(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |nonce| Run { name: "pdf", commit: "c1", branch: "main", nonce };
    let first = run(&app, &token, &pdf("workflow-1-pdf"), &[("invoice.png", RED)]).await;
    assert_eq!(first["passed"], true, "{first}");
    let id = send_with(&app, &token, &pdf("workflow-2-pdf"), &[], loose_config()).await;
    let rerun = finalize(&app, &token, &id, false).await;
    assert_eq!(build(2).await?.covered_by_build_id, None, "it doesn't follow #1: {rerun}");
    assert_eq!(rerun["passed"], false, "#1's result doesn't pass it: {rerun}");
    Ok(())
}

/// Nor does it finalize and follow its commit's unfinished build when it was sent another visualci.yml (sc-11034).
#[laravel::test]
async fn an_empty_rerun_with_another_visualci_yml_doesnt_finalize_the_unfinished_build(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |nonce| Run { name: "pdf", commit: "c1", branch: "main", nonce };
    send(&app, &token, &pdf("workflow-1-pdf"), &[("invoice.png", RED)]).await;
    quiet(build(1).await?.id).await?;
    let id = send_with(&app, &token, &pdf("workflow-2-pdf"), &[], loose_config()).await;
    let rerun = finalize(&app, &token, &id, false).await;
    assert_eq!(build(1).await?.state, "receiving", "#1 is left alone: {rerun}");
    assert_eq!(build(2).await?.covered_by_build_id, None, "{rerun}");
    assert_eq!(rerun["passed"], false, "{rerun}");
    Ok(())
}

/// Settings that hide more than none: a visualci.yml loosening.
fn loose_config() -> Value {
    json!({ "config": { "ignore": [
        { "snapshots": "**", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] }
    ] } })
}

#[laravel::test]
async fn an_empty_rerun_waits_for_the_review_of_the_build_that_covers_it(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |nonce| Run { name: "pdf", commit: "f1", branch: "feature", nonce };

    // #1: a feature branch's build adds a screenshot, which waits for review.
    let first = run(&app, &token, &pdf("workflow-1-pdf"), &[("invoice.png", RED)]).await;
    assert_eq!((&first["conclusion"], &first["review_state"]), (&json!("changes"), &json!("pending")), "{first}");

    // #2: the rerun's empty build waits for that review too.
    let rerun = run(&app, &token, &pdf("workflow-2-pdf"), &[]).await;
    assert_eq!(
        (&rerun["state"], &rerun["conclusion"], &rerun["review_state"], &rerun["passed"]),
        (&json!("completed"), &json!("changes"), &json!("pending"), &first["passed"]),
        "{rerun}"
    );
    let (status, conclusion, title) = check(2).await?;
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");
    assert!(title.starts_with("1 change waiting for review"), "{title}");

    // It can't be reviewed itself: the review belongs to #1.
    let via = app::domain::reviews::Via::default();
    let refused = app::domain::reviews::review(build(2).await?, None, &via, "approve", None, None).await?;
    assert!(refused.as_ref().is_err_and(|e| e.contains("Review build #1 instead")), "{refused:?}");

    // Approving #1 approves #2 as well, and #2's check passes.
    let approved = app::domain::reviews::review(build(1).await?, None, &via, "approve", None, None).await?;
    let approved = approved.expect("#1 is approved");
    app::events::BuildChanged { build_id: approved.id }.dispatch().await?;
    let rerun = fetch(&app, &token, &rerun["id"]).await;
    assert_eq!((&rerun["review_state"], &rerun["passed"]), (&json!("approved"), &json!(true)), "{rerun}");
    let (status, conclusion, title) = check(2).await?;
    assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("success")), "{title}");
    Ok(())
}

#[laravel::test]
async fn an_empty_rerun_of_a_build_still_processing_concludes_when_it_does(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |nonce| Run { name: "pdf", commit: "c1", branch: "main", nonce };

    // #1 is finalized, and its processing hasn't run yet.
    let first = send(&app, &token, &pdf("workflow-1-pdf"), &[("invoice.png", RED)]).await;
    let first_id = build(1).await?.id;
    db::query!("UPDATE builds SET state = 'processing', finalized_at = now() WHERE id = {first_id}").update().await?;

    // #2 waits for it, processing.
    let rerun = run(&app, &token, &pdf("workflow-2-pdf"), &[]).await;
    assert_eq!(rerun["state"], "processing", "{rerun}");
    assert!(warnings(&rerun).contains(&covered_warning(1)), "{rerun}");
    let (status, _, title) = check(2).await?;
    assert_eq!(status, "in_progress", "{title}");

    // #1 concludes, and #2 with it.
    let store = app::storage::BlobStore::current().await?;
    app::domain::processing::run(first_id, &store, &app::http::api::builds::renderer_version()).await?;
    let first = fetch(&app, &token, &json!(first)).await;
    assert_eq!(first["state"], "completed", "{first}");
    let rerun = fetch(&app, &token, &rerun["id"]).await;
    assert_eq!(
        (&rerun["state"], &rerun["conclusion"], &rerun["passed"]),
        (&json!("completed"), &first["conclusion"], &json!(true)),
        "{rerun}"
    );
    Ok(())
}

#[laravel::test]
async fn an_empty_build_with_no_earlier_build_of_its_suite_and_commit_still_fails(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let run_of = |name, commit, branch, nonce| Run { name, commit, branch, nonce };

    // #1: the pdf suite on c1, on main.
    let first = run(&app, &token, &run_of("pdf", "c1", "main", "w1-pdf"), &[("invoice.png", RED)]).await;
    assert_eq!(first["passed"], true, "{first}");

    // Nothing earlier at all, another suite, another commit, another branch: each fails as empty.
    for (number, name, commit, branch) in
        [(2, "browser", "c1", "main"), (3, "pdf", "c2", "main"), (4, "pdf", "c1", "feature")]
    {
        let nonce = format!("w{number}");
        let empty = run(&app, &token, &Run { name, commit, branch, nonce: &nonce }, &[]).await;
        assert_eq!(empty["number"], number);
        assert_eq!(
            (&empty["state"], &empty["conclusion"], &empty["passed"], &empty["error"]),
            (&json!("completed"), &json!("failed"), &json!(false), &json!(EMPTY_BUILD)),
            "{name} {commit} {branch}: {empty}"
        );
        assert_eq!(build(number).await?.covered_by_build_id, None);
        let (status, conclusion, title) = check(number).await?;
        assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("failure")), "{title}");
        assert!(title.starts_with("No snapshots were sent"), "{title}");
    }

    // An empty build never covers a later one: #5 (pdf on c2) fails too, rather than following #3.
    let empty = run(&app, &token, &run_of("pdf", "c2", "main", "w5"), &[]).await;
    assert_eq!(empty["error"], json!(EMPTY_BUILD), "{empty}");
    Ok(())
}

/// A workflow that runs on both push and pull_request sends a PR's commit twice. The second build was sent exactly what
/// the first was, so it follows it instead of comparing (and charging) again; a review of the first reaches it. A build
/// sent anything different is compared as usual (case studies, 9b).
#[laravel::test]
async fn a_second_run_that_sent_the_same_snapshots_follows_the_first(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };

    // #1: the push run adds a screenshot, which waits for review. #2: the pull_request run sends the same.
    let push = run(&app, &token, &pdf("f1", "push-run"), &[("invoice.png", RED)]).await;
    assert_eq!((&push["conclusion"], &push["review_state"]), (&json!("changes"), &json!("pending")), "{push}");
    let id = send(&app, &token, &pdf("f1", "pull-request-run"), &[("invoice.png", RED)]).await;
    db::query!("UPDATE builds SET pr_number = 7 WHERE number = 2").update().await?;
    let pull = finalize(&app, &token, &id, false).await;
    assert_eq!(
        (&pull["state"], &pull["conclusion"], &pull["review_state"]),
        (&json!("completed"), &json!("changes"), &json!("pending")),
        "{pull}"
    );
    assert!(warnings(&pull).contains(&twin_warning(1)), "{pull}");
    let (one, two) = (build(1).await?, build(2).await?);
    assert_eq!(two.covered_by_build_id, Some(one.id));
    // Its page names the build whose result it shows, with why, as a notice rather than a settings warning.
    let project = app::models::Project::find_or_fail(two.project_id).await?;
    let org = app::models::Organization::find_or_fail(project.organization_id).await?;
    let email = format!("{}@example.com", laravel::str::uuid7());
    let member =
        create!(app::models::User { pid: laravel::str::uuid7(), name: "Ana", email: email, staff: false }).await?;
    fixtures::member(&org, &member, "member").await?;
    let page =
        app.get(format!("/api/ui/orgs/{}/projects/{}/builds/2", org.slug, project.slug)).acting_as(&member).await;
    page.assert_ok();
    let body = page.json();
    let shown = body["build"].clone();
    assert_eq!(shown["follows"], json!({ "build": 1, "kind": "twin" }), "{shown}");
    assert!(!shown["warnings"].as_array().unwrap().contains(&json!(twin_warning(1))), "{shown}");
    // Under its own number and pull request, #1's result: its counts and snapshots, never #2's uncompared ones.
    assert_eq!((&shown["number"], &shown["pr_number"]), (&json!(2), &json!(7)), "{shown}");
    assert_eq!(shown["stats"], json!(app::domain::builds::stats(&one)), "{shown}");
    assert_eq!(two.stats, one.stats, "the lists of builds count #1's snapshots for it too");
    let ids: Vec<&str> = body["snapshots"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
    let ones: Vec<String> = app::models::Snapshot::query()
        .filter(app::models::Snapshot::build_id.eq(one.id))
        .get()
        .await?
        .into_iter()
        .map(|s| s.pid.to_string())
        .collect();
    assert_eq!(ids, ones, "{body}");
    assert_eq!(body["snapshots"][0]["state"], "added", "{body}");
    // Its snapshots were checked as they came in, as any build's are; nothing was compared again.
    assert_eq!(
        (&two.charged["image_diffs"], &two.charged["rendered_pages"]),
        (&json!(0), &json!(0)),
        "{}",
        two.charged
    );

    // Approving #1 approves #2.
    let via = app::domain::reviews::Via::default();
    let approved = app::domain::reviews::review(one, None, &via, "approve", None, None).await?.expect("approved");
    app::events::BuildChanged { build_id: approved.id }.dispatch().await?;
    let pull = fetch(&app, &token, &pull["id"]).await;
    assert_eq!((&pull["review_state"], &pull["passed"]), (&json!("approved"), &json!(true)), "{pull}");

    // A pull_request run that sent something else (a flaky screenshot) is compared on its own.
    let id = send(&app, &token, &pdf("f1", "third-run"), &[("invoice.png", BLUE)]).await;
    db::query!("UPDATE builds SET pr_number = 7 WHERE number = 3").update().await?;
    let other = finalize(&app, &token, &id, false).await;
    assert!(!warnings(&other).contains(&twin_warning(1)), "{other}");
    assert_eq!(build(3).await?.covered_by_build_id, None);

    // So is a re-run of the push run (#1 has no pull request either): it may follow other approvals or settings.
    run(&app, &token, &pdf("f1", "push-run-again"), &[("invoice.png", RED)]).await;
    assert_eq!(build(4).await?.covered_by_build_id, None);
    Ok(())
}

/// The first workflow's pdf jobs sent their snapshots, then another job failed and the finalizing job never ran: the
/// pdf build is still receiving. The rerun of the failed jobs carries the pdf jobs over without running them, so its pdf
/// build is empty: it finalizes the unfinished build and follows it (DocSpring PR #1482, builds 144 and 153).
#[laravel::test]
async fn an_empty_rerun_finalizes_the_unfinished_build_of_its_commit(app: Application) -> laravel::Result<()> {
    Box::pin(adopting(app)).await
}

async fn adopting(app: Application) -> laravel::Result<()> {
    use app::domain::reruns::adopted_warning;
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "main", nonce };

    // #1: sent, never finalized, quiet for 6 minutes. #2: the rerun, empty.
    send(&app, &token, &pdf("c1", "workflow-1-pdf"), &[("invoice.png", RED), ("receipt.png", BLUE)]).await;
    quiet(build(1).await?.id).await?;
    let rerun = run(&app, &token, &pdf("c1", "workflow-2-pdf"), &[]).await;
    let first = build(1).await?;
    assert_eq!(first.state, "completed", "{first:?}");
    let first_warnings: Vec<String> = serde_json::from_value(first.warnings.clone()).unwrap_or_default();
    assert!(first_warnings.contains(&adopted_warning(2)), "{first_warnings:?}");
    assert_eq!(app::domain::snapshots::of_build(first.id).await?.len(), 2);
    assert_eq!(rerun["state"], "completed", "{rerun}");
    assert_eq!(rerun["passed"], true, "{rerun}");
    assert_eq!(rerun["error"], Value::Null, "{rerun}");
    assert!(warnings(&rerun).contains(&covered_warning(1)), "{rerun}");
    assert_eq!(build(2).await?.covered_by_build_id, Some(first.id));
    assert_eq!(check(2).await?.1, check(1).await?.1);

    // #3 sent a minute ago (a workflow still uploading): an empty #4 doesn't cut it short, and fails as empty.
    send(&app, &token, &pdf("c2", "workflow-3-pdf"), &[("invoice.png", RED)]).await;
    let empty = run(&app, &token, &pdf("c2", "workflow-4-pdf"), &[]).await;
    assert_eq!(empty["error"], EMPTY_BUILD, "{empty}");
    assert_eq!(build(3).await?.state, "receiving");
    assert_eq!(build(4).await?.covered_by_build_id, None);
    Ok(())
}

/// The first workflow's build already failed because it was never finalized (given up on at the hour, or closed when
/// its GitHub Actions run failed): the empty rerun reopens it and follows it. A build that failed for another reason,
/// or one with a bundle still on its way, is left alone.
#[laravel::test]
async fn an_empty_rerun_reopens_a_build_that_failed_unfinished(app: Application) -> laravel::Result<()> {
    Box::pin(reopening(app)).await
}

async fn reopening(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "main", nonce };

    // #1 timed out, and #3 closed when its GitHub Actions run failed: their empty reruns, #2 and #4,
    // reopen them, finalize them and follow them.
    send(&app, &token, &pdf("c3", "workflow-1-pdf"), &[("invoice.png", RED)]).await;
    let id = build(1).await?.id;
    db::query!(
        "UPDATE builds SET updated_at = now() - interval '61 minutes', created_at = now() - interval '62 minutes' \
         WHERE id = {id}"
    )
    .update()
    .await?;
    db::query!("UPDATE snapshots SET updated_at = now() - interval '61 minutes' WHERE build_id = {id}")
        .update()
        .await?;
    assert_eq!(app::domain::processing::expire_abandoned(Some(build(1).await?.project_id)).await?, 1);
    assert_eq!(build(1).await?.state, "failed");
    let rerun = run(&app, &token, &pdf("c3", "workflow-2-pdf"), &[]).await;
    let reopened = build(1).await?;
    assert_eq!((reopened.state.as_str(), reopened.error.as_deref()), ("completed", None), "{reopened:?}");
    assert_eq!(rerun["state"], "completed", "{rerun}");
    assert_eq!(rerun["error"], Value::Null, "{rerun}");
    assert_eq!(build(2).await?.covered_by_build_id, Some(reopened.id));

    send(&app, &token, &pdf("c4", "workflow-3-pdf"), &[("invoice.png", RED)]).await;
    let (id, error) = (build(3).await?.id, app::domain::processing::run_ended_error("cancelled", "https://x/runs/3"));
    db::query!("UPDATE builds SET state = 'failed', conclusion = 'failed', error = {error} WHERE id = {id}")
        .update()
        .await?;
    let rerun = run(&app, &token, &pdf("c4", "workflow-4-pdf"), &[]).await;
    assert_eq!(build(3).await?.state, "completed");
    assert_eq!(rerun["error"], Value::Null, "{rerun}");

    // #5 failed for another reason: it stays failed, and its empty rerun #6 fails as empty.
    send(&app, &token, &pdf("c5", "workflow-5-pdf"), &[("invoice.png", RED)]).await;
    let id = build(5).await?.id;
    db::query!("UPDATE builds SET state = 'failed', conclusion = 'failed', error = 'boom' WHERE id = {id}")
        .update()
        .await?;
    let empty = run(&app, &token, &pdf("c5", "workflow-6-pdf"), &[]).await;
    assert_eq!(empty["error"], EMPTY_BUILD, "{empty}");
    assert_eq!(build(5).await?.state, "failed");

    // #7 is quiet, but a bundle is still on its way: its empty rerun #8 leaves it alone.
    send(&app, &token, &pdf("c6", "workflow-7-pdf"), &[("invoice.png", RED)]).await;
    let id = build(7).await?.id;
    quiet(id).await?;
    db::query!(
        "INSERT INTO bundle_uploads (pid, build_id, object_key, entries, files, compressed_bytes, unpacked_bytes, \
           updated_at) VALUES (gen_random_uuid(), {id}, 'k', '[]', 1, 1, 1, now() - interval '6 minutes')"
    )
    .update()
    .await?;
    let empty = run(&app, &token, &pdf("c6", "workflow-8-pdf"), &[]).await;
    assert_eq!(empty["error"], EMPTY_BUILD, "{empty}");
    assert_eq!(build(7).await?.state, "receiving");
    Ok(())
}

/// Nothing has arrived for this build for 6 minutes.
async fn quiet(id: i64) -> laravel::Result<()> {
    db::query!(
        "UPDATE builds SET updated_at = now() - interval '6 minutes', created_at = now() - interval '7 minutes' \
         WHERE id = {id}"
    )
    .update()
    .await?;
    db::query!("UPDATE snapshots SET updated_at = now() - interval '6 minutes' WHERE build_id = {id}").update().await?;
    Ok(())
}

/// A CI run that skipped the suite's jobs, their inputs unchanged: a subset build finished empty on purpose.
async fn skip(app: &Application, token: &str, run: &Run<'_>) -> Value {
    skip_with(app, token, run, json!({})).await
}

async fn skip_with(app: &Application, token: &str, run: &Run<'_>, extra: Value) -> Value {
    let mut extra = extra;
    extra["subset"] = json!(true);
    let id = send_with(app, token, run, &[], extra).await;
    let done = app
        .post(format!("/api/v1/builds/{id}/finalize"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "empty_reason": "inputs unchanged" }))
        .await;
    done.assert_ok();
    done.json().clone()
}

/// A subset build that sent these screenshots and skipped the rest.
async fn subset(app: &Application, token: &str, run: &Run<'_>, shots: &[(&str, [u8; 3])]) -> Value {
    let id = send_with(app, token, run, shots, json!({ "subset": true })).await;
    finalize(app, token, &id, false).await
}

/// Approve or reject build #number, and let what follows it take the result (as the review routes do).
async fn review(number: i64, action: &str) -> laravel::Result<Build> {
    let via = app::domain::reviews::Via::default();
    let reviewed = app::domain::reviews::review(build(number).await?, None, &via, action, None, None).await?;
    let reviewed = reviewed.expect("reviewed");
    app::events::BuildChanged { build_id: reviewed.id }.dispatch().await?;
    Ok(reviewed)
}

/// The main branch's first build of the pdf suite: its screenshots are the approved baseline.
async fn main_baseline(app: &Application, token: &str) -> Value {
    let first =
        run(app, token, &Run { name: "pdf", commit: "c1", branch: "main", nonce: "main-1" }, &[("invoice.png", RED)])
            .await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");
    first
}

/// A branch's build has a change waiting for review. The next push changes nothing for the suite, so CI skips its jobs
/// and finishes its build empty on purpose: that build mustn't pass on the old baseline. It waits for the review, and
/// approving the earlier build turns it green (sc-9763).
#[laravel::test]
async fn a_skipped_build_waits_for_the_review_of_the_branchs_pending_build(app: Application) -> laravel::Result<()> {
    Box::pin(skipped_behind_pending(app)).await
}

async fn skipped_behind_pending(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };
    main_baseline(&app, &token).await;

    // #2: the branch changes the invoice, which waits for review.
    let changed = run(&app, &token, &pdf("f1", "w2"), &[("invoice.png", BLUE)]).await;
    assert_eq!((&changed["conclusion"], &changed["review_state"]), (&json!("changes"), &json!("pending")), "{changed}");

    // #3: the next push skips the suite. It shows #2's result: pending, its check not a success.
    let skipped = skip(&app, &token, &pdf("f2", "w3")).await;
    assert_eq!(
        (&skipped["state"], &skipped["conclusion"], &skipped["review_state"]),
        (&json!("completed"), &json!("changes"), &json!("pending")),
        "{skipped}"
    );
    assert!(warnings(&skipped).contains(&behind_warning(2)), "{skipped}");
    assert_eq!(build(3).await?.covered_by_build_id, Some(build(2).await?.id));
    let (status, conclusion, title) = check(3).await?;
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");
    assert!(title.ends_with("(build #2)"), "{title}");

    // #4: a rerun at yet another commit follows #2 too, not #3.
    let again = skip(&app, &token, &pdf("f3", "w4")).await;
    assert!(warnings(&again).contains(&behind_warning(2)), "{again}");
    assert_eq!(build(4).await?.covered_by_build_id, Some(build(2).await?.id));

    // #3 can't be reviewed itself. Approving #2 turns #3 and #4 green, checks and all.
    let via = app::domain::reviews::Via::default();
    let refused = app::domain::reviews::review(build(3).await?, None, &via, "approve", None, None).await?;
    assert!(refused.as_ref().is_err_and(|e| e.contains("Review build #2 instead")), "{refused:?}");
    review(2, "approve").await?;
    for (number, id) in [(3, &skipped["id"]), (4, &again["id"])] {
        let shown = fetch(&app, &token, id).await;
        assert_eq!((&shown["review_state"], &shown["passed"]), (&json!("approved"), &json!(true)), "{shown}");
        let (status, conclusion, title) = check(number).await?;
        assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("success")), "{title}");
    }

    // #5: the next skip passes straight away, on the baseline #2's approval made.
    let next = skip(&app, &token, &pdf("f4", "w5")).await;
    assert_eq!((&next["conclusion"], &next["passed"]), (&json!("unchanged"), &json!(true)), "{next}");
    assert_eq!(build(5).await?.covered_by_build_id, None);
    Ok(())
}

/// The branch's last build was rejected, or failed: a skipped build is rejected, or fails, with it.
#[laravel::test]
async fn a_skipped_build_behind_a_rejected_or_failed_build_doesnt_pass(app: Application) -> laravel::Result<()> {
    Box::pin(skipped_behind_rejected(app)).await
}

async fn skipped_behind_rejected(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    main_baseline(&app, &token).await;

    // #2 rejected; #3 skips.
    run(&app, &token, &Run { name: "pdf", commit: "f1", branch: "feature", nonce: "w2" }, &[("invoice.png", BLUE)])
        .await;
    review(2, "reject").await?;
    let skipped = skip(&app, &token, &Run { name: "pdf", commit: "f2", branch: "feature", nonce: "w3" }).await;
    assert_eq!((&skipped["review_state"], &skipped["passed"]), (&json!("rejected"), &json!(false)), "{skipped}");
    assert!(warnings(&skipped).contains(&behind_warning(2)), "{skipped}");
    let (status, conclusion, title) = check(3).await?;
    assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("failure")), "{title}");

    // #4 on another branch failed (as `mirror` fails a follower of a failed build); #5 skips and fails too.
    run(&app, &token, &Run { name: "pdf", commit: "g1", branch: "other", nonce: "w4" }, &[("invoice.png", BLUE)]).await;
    let id = build(4).await?.id;
    db::query!(
        "UPDATE builds SET state = 'failed', conclusion = 'failed', review_state = 'none', error = 'boom' \
         WHERE id = {id}"
    )
    .update()
    .await?;
    let skipped = skip(&app, &token, &Run { name: "pdf", commit: "g2", branch: "other", nonce: "w5" }).await;
    assert_eq!(
        (&skipped["state"], &skipped["conclusion"], &skipped["passed"], &skipped["error"]),
        (&json!("completed"), &json!("failed"), &json!(false), &json!("Build #4 failed: boom")),
        "{skipped}"
    );
    let (status, conclusion, title) = check(5).await?;
    assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("failure")), "{title}");
    Ok(())
}

/// The branch's last build is approved, auto-approved or unchanged: a skipped build carries the baseline forward and
/// passes, as before. So does the default branch's.
#[laravel::test]
async fn a_skipped_build_behind_a_settled_build_carries_the_baseline(app: Application) -> laravel::Result<()> {
    Box::pin(skipped_behind_settled(app)).await
}

async fn skipped_behind_settled(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let on = |branch, commit, nonce| Run { name: "pdf", commit, branch, nonce };
    main_baseline(&app, &token).await;

    // Behind main's auto-approved first build (#1): #2 passes, unchanged, following nothing.
    let skipped = skip(&app, &token, &on("main", "c2", "w2")).await;
    assert_eq!(
        (&skipped["conclusion"], &skipped["review_state"], &skipped["passed"]),
        (&json!("unchanged"), &json!("auto_approved"), &json!(true)),
        "{skipped}"
    );
    assert_eq!(build(2).await?.covered_by_build_id, None);

    // Behind a branch's unchanged build (#3): #4 passes.
    let same = run(&app, &token, &on("feature", "f1", "w3"), &[("invoice.png", RED)]).await;
    assert_eq!(same["conclusion"], "unchanged", "{same}");
    let skipped = skip(&app, &token, &on("feature", "f2", "w4")).await;
    assert_eq!((&skipped["passed"], &skipped["conclusion"]), (&json!(true), &json!("unchanged")), "{skipped}");
    assert_eq!(build(4).await?.covered_by_build_id, None);

    // Behind a branch's approved build (#5): #6 passes straight away.
    run(&app, &token, &on("approved", "a1", "w5"), &[("invoice.png", BLUE)]).await;
    review(5, "approve").await?;
    let skipped = skip(&app, &token, &on("approved", "a2", "w6")).await;
    assert_eq!((&skipped["passed"], &skipped["conclusion"]), (&json!(true), &json!("unchanged")), "{skipped}");
    assert_eq!(build(6).await?.covered_by_build_id, None);
    let (_, conclusion, title) = check(6).await?;
    assert_eq!(conclusion.as_deref(), Some("success"), "{title}");
    Ok(())
}

/// The default branch too: a pending main build behind a skipped main build is the same hole. And only the same
/// branch, suite and environment count.
#[laravel::test]
async fn a_skipped_build_on_the_default_branch_waits_too_and_only_its_own_suite_counts(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(skipped_on_main(app)).await
}

async fn skipped_on_main(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    main_baseline(&app, &token).await;

    // #2: main changes the invoice, pending. #3: main skips, and waits.
    let changed =
        run(&app, &token, &Run { name: "pdf", commit: "c2", branch: "main", nonce: "w2" }, &[("invoice.png", BLUE)])
            .await;
    assert_eq!(changed["review_state"], "pending", "{changed}");
    let skipped = skip(&app, &token, &Run { name: "pdf", commit: "c3", branch: "main", nonce: "w3" }).await;
    assert_eq!(skipped["review_state"], "pending", "{skipped}");
    assert_eq!(build(3).await?.covered_by_build_id, Some(build(2).await?.id));
    let (status, conclusion, title) = check(3).await?;
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");

    // Another branch, another suite, another environment: #2 doesn't count, and each passes on its baseline.
    for (number, name, branch, environment) in
        [(4, "pdf", "feature", "ci"), (5, "browser", "main", "ci"), (6, "pdf", "main", "linux-arm")]
    {
        let nonce = format!("w{number}");
        let run = Run { name, commit: "c4", branch, nonce: &nonce };
        let other = skip_with(&app, &token, &run, json!({ "environment": environment })).await;
        assert_eq!(other["number"], number);
        assert_eq!((&other["passed"], &other["error"]), (&json!(true), &Value::Null), "{name} {branch}: {other}");
        assert_eq!(build(number).await?.covered_by_build_id, None, "{name} {branch} {environment}");
    }

    review(2, "approve").await?;
    let skipped = fetch(&app, &token, &skipped["id"]).await;
    assert_eq!((&skipped["review_state"], &skipped["passed"]), (&json!("approved"), &json!(true)), "{skipped}");
    Ok(())
}

/// An empty build that isn't empty on purpose (no allow_empty) still fails as empty, behind a pending build too; a
/// build that sent snapshots is compared as usual; and a same-commit rerun still follows its commit's build (covering,
/// or the unfinished one it finalizes), not the branch's.
#[laravel::test]
async fn the_branch_rule_leaves_accidental_empty_builds_sent_builds_and_same_commit_reruns_alone(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(branch_rule_precedence(app)).await
}

async fn branch_rule_precedence(app: Application) -> laravel::Result<()> {
    use app::domain::reruns::adopted_warning;
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };
    main_baseline(&app, &token).await;

    // #2 pending. #3: an accidental empty subset build at a new commit fails as empty.
    run(&app, &token, &pdf("f1", "w2"), &[("invoice.png", BLUE)]).await;
    let id = send_with(&app, &token, &pdf("f2", "w3"), &[], json!({ "subset": true })).await;
    let empty = finalize(&app, &token, &id, false).await;
    assert_eq!((&empty["error"], &empty["passed"]), (&json!(EMPTY_BUILD), &json!(false)), "{empty}");
    assert_eq!(build(3).await?.covered_by_build_id, None);

    // #4 sent snapshots at a new commit: compared as usual (the same change, pending on its own).
    let sent = run(&app, &token, &pdf("f3", "w4"), &[("invoice.png", BLUE)]).await;
    assert_eq!((&sent["conclusion"], &sent["review_state"]), (&json!("changes"), &json!("pending")), "{sent}");
    assert_eq!(build(4).await?.covered_by_build_id, None);
    assert!(!warnings(&sent).iter().any(|w| w.contains("on purpose")), "{sent}");

    // #5: a skipped rerun of #4's commit follows #4 as a covered rerun.
    let rerun = skip(&app, &token, &pdf("f3", "w5")).await;
    assert!(warnings(&rerun).contains(&covered_warning(4)), "{rerun}");
    assert!(!warnings(&rerun).contains(&behind_warning(4)), "{rerun}");
    assert_eq!(build(5).await?.covered_by_build_id, Some(build(4).await?.id));

    // #6 sent but never finalized, quiet; #7, its skipped rerun, finalizes it and follows it.
    send(&app, &token, &pdf("f4", "w6"), &[("invoice.png", RED)]).await;
    quiet(build(6).await?.id).await?;
    let rerun = skip(&app, &token, &pdf("f4", "w7")).await;
    let adopted = build(6).await?;
    let adopted_warnings: Vec<String> = serde_json::from_value(adopted.warnings.clone()).unwrap_or_default();
    assert!(adopted_warnings.contains(&adopted_warning(7)), "{adopted_warnings:?}");
    assert_eq!(build(7).await?.covered_by_build_id, Some(adopted.id));
    assert!(warnings(&rerun).contains(&covered_warning(6)), "{rerun}");
    // #6 went back to the baseline: #7 passes with it.
    assert_eq!(rerun["passed"], true, "{rerun}");
    Ok(())
}

/// A subset build that sent one group and skipped another: a skipped snapshot the branch's previous build changed
/// without an approval is carried from that build, not the baseline, and waits for a review here; a rejected one keeps
/// its rejection; an approved one carries the baseline as before.
#[laravel::test]
async fn a_partial_subset_build_carries_the_branchs_unreviewed_changes(app: Application) -> laravel::Result<()> {
    Box::pin(partial_subset(app)).await
}

async fn partial_subset(app: Application) -> laravel::Result<()> {
    use app::domain::reruns::unreviewed_carry_warning;
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (invoice, receipt) = ("invoices/a/invoice.png", "receipts/a/receipt.png");
    let on = |branch, commit, nonce| Run { name: "pdf", commit, branch, nonce };
    let first = run(&app, &token, &on("main", "c1", "w1"), &[(invoice, RED), (receipt, RED)]).await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");

    // #2: the branch changes the invoice and adds a statement. #3 sends the receipts group only.
    let statement = "statements/a/statement.png";
    run(&app, &token, &on("feature", "f1", "w2"), &[(invoice, BLUE), (receipt, RED), (statement, BLUE)]).await;
    let partial = subset(&app, &token, &on("feature", "f2", "w3"), &[(receipt, RED)]).await;
    assert_eq!((&partial["conclusion"], &partial["review_state"]), (&json!("changes"), &json!("pending")), "{partial}");
    assert!(warnings(&partial).contains(&unreviewed_carry_warning(2, 2)), "{partial}");
    let rows = app::domain::snapshots::of_build(build(3).await?.id).await?;
    let state = |name: &str| rows.iter().find(|s| s.name == name).map(|s| s.state.clone());
    assert_eq!(
        (state(invoice).as_deref(), state(receipt).as_deref(), state(statement).as_deref()),
        (Some("changed"), Some("unchanged"), Some("added"))
    );
    let (status, conclusion, title) = check(3).await?;
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");
    // Approved here, it's green.
    review(3, "approve").await?;
    assert_eq!(fetch(&app, &token, &partial["id"]).await["passed"], true);

    // #4 changes the invoice again and is rejected; #5 skips it and comes out rejected.
    run(&app, &token, &on("rejected", "r1", "w4"), &[(invoice, BLUE), (receipt, RED)]).await;
    review(4, "reject").await?;
    let partial = subset(&app, &token, &on("rejected", "r2", "w5"), &[(receipt, RED)]).await;
    assert_eq!((&partial["review_state"], &partial["passed"]), (&json!("rejected"), &json!(false)), "{partial}");
    let (_, conclusion, title) = check(5).await?;
    assert_eq!(conclusion.as_deref(), Some("failure"), "{title}");

    // #6 changes the invoice and is approved; #7 skips it and passes, on the baseline the approval made.
    run(&app, &token, &on("approved", "p1", "w6"), &[(invoice, BLUE), (receipt, BLUE)]).await;
    review(6, "approve").await?;
    let partial = subset(&app, &token, &on("approved", "p2", "w7"), &[(receipt, BLUE)]).await;
    assert_eq!((&partial["conclusion"], &partial["passed"]), (&json!("unchanged"), &json!(true)), "{partial}");
    assert!(!warnings(&partial).iter().any(|w| w.contains("last build of the suite, and not approved")), "{partial}");
    Ok(())
}

/// The branch's last build was approved as it was (the default branch's first build): its snapshots have no review of
/// their own, and none of them is an unreviewed change, so a partial subset build behind it carries the baseline.
#[laravel::test]
async fn a_partial_subset_build_behind_an_auto_approved_build_carries_nothing_unreviewed(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(behind_auto_approved(app)).await
}

async fn behind_auto_approved(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (invoice, receipt) = ("invoices/a/invoice.png", "receipts/a/receipt.png");
    let on = |branch, commit, nonce| Run { name: "pdf", commit, branch, nonce };
    let first = run(&app, &token, &on("main", "c1", "w1"), &[(invoice, RED), (receipt, RED)]).await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");
    let partial = subset(&app, &token, &on("main", "c2", "w2"), &[(receipt, RED)]).await;
    assert_eq!((&partial["conclusion"], &partial["passed"]), (&json!("unchanged"), &json!(true)), "{partial}");
    assert!(!warnings(&partial).iter().any(|w| w.contains("last build of the suite, and not approved")), "{partial}");
    Ok(())
}

/// Main's last build was superseded by another branch's review: a skipped main build stands on that review. A
/// rejection keeps it rejected and a superseding build still waiting keeps it waiting; only an approval lets it carry
/// the baseline.
#[laravel::test]
async fn a_skipped_build_behind_a_superseded_build_follows_what_superseded_it(app: Application) -> laravel::Result<()> {
    Box::pin(skipped_behind_superseded(app)).await
}

/// Build #number (a PR build whose history has `parent`) was reviewed: the older pending builds it covers are
/// superseded, as the review routes do, and what follows them hears it.
async fn supersede(number: i64, parent: &str) -> laravel::Result<()> {
    let id = build(number).await?.id;
    let parents = json!([parent]);
    db::query!("UPDATE builds SET parent_commits = {parents} WHERE id = {id}").update().await?;
    for superseded in app::domain::reviews::supersede_older(&build(number).await?).await? {
        app::events::BuildChanged { build_id: superseded }.dispatch().await?;
    }
    Ok(())
}

async fn skipped_behind_superseded(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let on = |branch, commit, nonce| Run { name: "pdf", commit, branch, nonce };
    main_baseline(&app, &token).await;

    // #2: main changes the invoice, pending. #3, a PR build on top of it, is rejected and supersedes #2.
    run(&app, &token, &on("main", "c2", "w2"), &[("invoice.png", BLUE)]).await;
    run(&app, &token, &on("feature", "f1", "w3"), &[("invoice.png", BLUE)]).await;
    review(3, "reject").await?;
    supersede(3, "c2").await?;
    assert_eq!(build(2).await?.review_state, "superseded");
    // #4: main skips. It follows #3, rejected.
    let skipped = skip(&app, &token, &on("main", "c3", "w4")).await;
    assert_eq!((&skipped["review_state"], &skipped["passed"]), (&json!("rejected"), &json!(false)), "{skipped}");
    assert!(warnings(&skipped).contains(&behind_warning(3)), "{skipped}");
    assert_eq!(build(4).await?.covered_by_build_id, Some(build(3).await?.id));
    let (_, conclusion, title) = check(4).await?;
    assert_eq!(conclusion.as_deref(), Some("failure"), "{title}");

    // The browser suite: #5 is main's first build, #6 changes it on main (pending) and is superseded by #7, a PR build
    // that's pending again (its review undone). The skipped #8 waits for #7, and #7's approval turns it green.
    let browser = |branch, commit, nonce| Run { name: "browser", commit, branch, nonce };
    run(&app, &token, &browser("main", "c1", "w5a"), &[("home.png", RED)]).await;
    run(&app, &token, &browser("main", "c2", "w5"), &[("home.png", BLUE)]).await;
    run(&app, &token, &browser("feature", "f1", "w6"), &[("home.png", BLUE)]).await;
    review(7, "reject").await?;
    supersede(7, "c2").await?;
    let id = build(7).await?.id;
    db::query!("UPDATE builds SET review_state = 'pending' WHERE id = {id}").update().await?;
    db::query!("UPDATE snapshots SET review = NULL WHERE build_id = {id}").update().await?;
    assert_eq!(build(6).await?.review_state, "superseded");
    let skipped = skip(&app, &token, &browser("main", "c3", "w7")).await;
    assert_eq!(skipped["review_state"], "pending", "{skipped}");
    assert_eq!(build(8).await?.covered_by_build_id, Some(id));
    let (status, conclusion, title) = check(8).await?;
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");
    review(7, "approve").await?;
    let skipped = fetch(&app, &token, &skipped["id"]).await;
    assert_eq!((&skipped["review_state"], &skipped["passed"]), (&json!("approved"), &json!(true)), "{skipped}");

    // A superseding approval settles it: main's next skip carries the baseline and passes on its own.
    let next = skip(&app, &token, &browser("main", "c4", "w9")).await;
    assert_eq!((&next["conclusion"], &next["passed"]), (&json!("unchanged"), &json!(true)), "{next}");
    assert_eq!(build(9).await?.covered_by_build_id, None);
    Ok(())
}

/// A partial subset build whose branch's previous build is still being compared waits for it, then carries its
/// unreviewed changes. If it's still being compared after the wait, the build carries what's known and waits for a
/// review, never passing on its own.
#[laravel::test]
async fn a_partial_subset_build_waits_for_the_branchs_previous_build(app: Application) -> laravel::Result<()> {
    Box::pin(partial_subset_waits(app)).await
}

async fn partial_subset_waits(app: Application) -> laravel::Result<()> {
    use app::domain::reruns::{WAIT_FOR_PREVIOUS_MINUTES, unfinished_previous_warning, unreviewed_carry_warning};
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (invoice, receipt) = ("invoices/a/invoice.png", "receipts/a/receipt.png");
    let on = |branch, commit, nonce| Run { name: "pdf", commit, branch, nonce };
    let store = app::storage::BlobStore::current().await?;
    let renderer = app::http::api::builds::renderer_version();
    run(&app, &token, &on("main", "c1", "w1"), &[(invoice, RED), (receipt, RED)]).await;

    // #2 changes the invoice, finalized, its processing not run yet. #3 sends only the receipts group: it waits.
    send(&app, &token, &on("feature", "f1", "w2"), &[(invoice, BLUE), (receipt, RED)]).await;
    let second = build(2).await?.id;
    db::query!("UPDATE builds SET state = 'processing', finalized_at = now() WHERE id = {second}").update().await?;
    let waiting = subset(&app, &token, &on("feature", "f2", "w3"), &[(receipt, RED)]).await;
    assert_eq!(waiting["state"], "processing", "{waiting}");
    // #2 concludes, and #3 with it, carrying #2's unreviewed invoice.
    app::domain::processing::run(second, &store, &renderer).await?;
    let done = fetch(&app, &token, &waiting["id"]).await;
    assert_eq!(
        (&done["state"], &done["conclusion"], &done["review_state"]),
        (&json!("completed"), &json!("changes"), &json!("pending")),
        "{done}"
    );
    assert!(warnings(&done).contains(&unreviewed_carry_warning(1, 2)), "{done}");

    // #4 on another branch, unchanged and settled; #5 still processing. #6 waits, and after the wait carries what's
    // known (nothing unreviewed) and still waits for a review, its check not a success.
    run(&app, &token, &on("other", "g1", "w4"), &[(invoice, RED), (receipt, RED)]).await;
    send(&app, &token, &on("other", "g2", "w5"), &[(invoice, BLUE), (receipt, RED)]).await;
    let fifth = build(5).await?.id;
    db::query!("UPDATE builds SET state = 'processing', finalized_at = now() WHERE id = {fifth}").update().await?;
    let waiting = subset(&app, &token, &on("other", "g3", "w6"), &[(receipt, RED)]).await;
    assert_eq!(waiting["state"], "processing", "{waiting}");
    let sixth = build(6).await?.id;
    let minutes = WAIT_FOR_PREVIOUS_MINUTES + 1;
    db::query!(
        "UPDATE builds SET finalized_at = now() - make_interval(mins => {minutes}), \
           created_at = now() - make_interval(mins => {minutes}) WHERE id = {sixth}"
    )
    .update()
    .await?;
    app::domain::processing::run(sixth, &store, &renderer).await?;
    let held = fetch(&app, &token, &waiting["id"]).await;
    assert_eq!(
        (&held["state"], &held["conclusion"], &held["review_state"]),
        (&json!("completed"), &json!("changes"), &json!("pending")),
        "{held}"
    );
    assert!(warnings(&held).contains(&unfinished_previous_warning(5)), "{held}");
    let (status, conclusion, title) = check(6).await?;
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");
    Ok(())
}

/// The branch's previous build was sent its snapshots but never finalized (another job failed before the finalizing
/// one), and the next push skips the suite. The skipped build mustn't pass on the older baseline: it finalizes that
/// build (quiet) or reopens it (given up on), and stands on its review; while it's still receiving, it waits. A partial
/// subset build carries from it once it's finalized.
#[laravel::test]
async fn a_skipped_build_finalizes_and_follows_the_branchs_unfinished_build(app: Application) -> laravel::Result<()> {
    Box::pin(behind_unfinished(app)).await
}

async fn behind_unfinished(app: Application) -> laravel::Result<()> {
    use app::domain::reruns::{adopted_on_branch_warning, unreviewed_carry_warning};
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let on = |branch, commit, nonce| Run { name: "pdf", commit, branch, nonce };
    main_baseline(&app, &token).await;
    let pending = |build: &Value| (build["state"].clone(), build["review_state"].clone());
    let waiting = (json!("completed"), json!("pending"));

    // Quiet: #2 sent, never finalized. #3 skips: it finalizes #2 and follows it, waiting for its review.
    send(&app, &token, &on("feature", "f1", "w2"), &[("invoice.png", BLUE)]).await;
    quiet(build(2).await?.id).await?;
    let skipped = skip(&app, &token, &on("feature", "f2", "w3")).await;
    let adopted = build(2).await?;
    assert_eq!((adopted.state.as_str(), adopted.review_state.as_str()), ("completed", "pending"), "{adopted:?}");
    let adopted_warnings: Vec<String> = serde_json::from_value(adopted.warnings.clone()).unwrap_or_default();
    assert!(adopted_warnings.contains(&adopted_on_branch_warning(3)), "{adopted_warnings:?}");
    assert_eq!(pending(&skipped), waiting, "{skipped}");
    assert_eq!(build(3).await?.covered_by_build_id, Some(adopted.id));
    let (status, conclusion, title) = check(3).await?;
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");

    // Still receiving: #5 waits, processing. Once #4 is quiet, #5's next run finalizes it and follows it.
    send(&app, &token, &on("active", "a1", "w4"), &[("invoice.png", BLUE)]).await;
    let skipped = skip(&app, &token, &on("active", "a2", "w5")).await;
    assert_eq!(skipped["state"], "processing", "{skipped}");
    assert_eq!(build(4).await?.state, "receiving");
    let (status, _, title) = check(5).await?;
    assert_eq!(status, "in_progress", "{title}");
    quiet(build(4).await?.id).await?;
    let store = app::storage::BlobStore::current().await?;
    let renderer = app::http::api::builds::renderer_version();
    app::domain::processing::run(build(5).await?.id, &store, &renderer).await?;
    assert_eq!(build(4).await?.state, "completed");
    let skipped = fetch(&app, &token, &skipped["id"]).await;
    assert_eq!(pending(&skipped), waiting, "{skipped}");
    assert_eq!(build(5).await?.covered_by_build_id, Some(build(4).await?.id));

    // Timed out: #7 reopens #6 and follows it, rather than failing with "Timed out".
    send(&app, &token, &on("gone", "g1", "w6"), &[("invoice.png", BLUE)]).await;
    let id = build(6).await?.id;
    db::query!(
        "UPDATE builds SET updated_at = now() - interval '61 minutes', created_at = now() - interval '62 minutes' \
         WHERE id = {id}"
    )
    .update()
    .await?;
    db::query!("UPDATE snapshots SET updated_at = now() - interval '61 minutes' WHERE build_id = {id}")
        .update()
        .await?;
    app::domain::processing::expire_abandoned(Some(build(6).await?.project_id)).await?;
    assert_eq!(build(6).await?.state, "failed");
    let skipped = skip(&app, &token, &on("gone", "g2", "w7")).await;
    assert_eq!(build(6).await?.state, "completed");
    assert_eq!(pending(&skipped), waiting, "{skipped}");
    assert_eq!(skipped["error"], Value::Null, "{skipped}");
    assert_eq!(build(7).await?.covered_by_build_id, Some(id));

    // A partial subset build behind an unfinished build: it finalizes it, then carries its unreviewed invoice.
    let (invoice, receipt) = ("invoices/a/invoice.png", "receipts/a/receipt.png");
    let docs = |branch, commit, nonce| Run { name: "docs", commit, branch, nonce };
    run(&app, &token, &docs("main", "c1", "w8"), &[(invoice, RED), (receipt, RED)]).await;
    send(&app, &token, &docs("feature", "f1", "w9"), &[(invoice, BLUE), (receipt, RED)]).await;
    quiet(build(9).await?.id).await?;
    let partial = subset(&app, &token, &docs("feature", "f2", "w10"), &[(receipt, RED)]).await;
    let partial = fetch(&app, &token, &partial["id"]).await;
    assert_eq!(build(9).await?.state, "completed");
    assert_eq!(
        (&partial["state"], &partial["conclusion"], &partial["review_state"]),
        (&json!("completed"), &json!("changes"), &json!("pending")),
        "{partial}"
    );
    assert!(warnings(&partial).contains(&unreviewed_carry_warning(1, 9)), "{partial}");
    Ok(())
}

/// A skipped build already follows the branch's pending build when a pull request's review supersedes that build: it
/// follows the superseding build from then on. A rejection keeps it rejected (never a neutral "Superseded" check), and
/// only an approval passes it.
#[laravel::test]
async fn a_follower_of_a_build_superseded_later_follows_the_superseding_build(app: Application) -> laravel::Result<()> {
    Box::pin(follower_superseded_later(app)).await
}

async fn follower_superseded_later(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    main_baseline(&app, &token).await;
    let pdf = |branch, commit, nonce| Run { name: "pdf", commit, branch, nonce };

    // #2 main pending; #3 skips and follows it; then #4, a PR build on top of c2, is rejected and supersedes #2.
    run(&app, &token, &pdf("main", "c2", "w2"), &[("invoice.png", BLUE)]).await;
    let skipped = skip(&app, &token, &pdf("main", "c3", "w3")).await;
    assert_eq!(skipped["review_state"], "pending", "{skipped}");
    assert_eq!(build(3).await?.covered_by_build_id, Some(build(2).await?.id));
    run(&app, &token, &pdf("feature", "f1", "w4"), &[("invoice.png", BLUE)]).await;
    review(4, "reject").await?;
    supersede(4, "c2").await?;
    assert_eq!(build(2).await?.review_state, "superseded");
    let skipped = fetch(&app, &token, &skipped["id"]).await;
    assert_eq!((&skipped["review_state"], &skipped["passed"]), (&json!("rejected"), &json!(false)), "{skipped}");
    assert_eq!(build(3).await?.covered_by_build_id, Some(build(4).await?.id));
    let (status, conclusion, title) = check(3).await?;
    assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("failure")), "{title}");

    // The same order with an approval: the follower passes.
    let browser = |branch, commit, nonce| Run { name: "browser", commit, branch, nonce };
    run(&app, &token, &browser("main", "c1", "w5"), &[("home.png", RED)]).await;
    run(&app, &token, &browser("main", "c2", "w6"), &[("home.png", BLUE)]).await;
    let skipped = skip(&app, &token, &browser("main", "c3", "w7")).await;
    assert_eq!(build(7).await?.covered_by_build_id, Some(build(6).await?.id));
    run(&app, &token, &browser("feature", "f1", "w8"), &[("home.png", BLUE)]).await;
    review(8, "approve").await?;
    supersede(8, "c2").await?;
    let skipped = fetch(&app, &token, &skipped["id"]).await;
    assert_eq!((&skipped["review_state"], &skipped["passed"]), (&json!("approved"), &json!(true)), "{skipped}");
    let (status, conclusion, title) = check(7).await?;
    assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("success")), "{title}");
    Ok(())
}

/// The branch's previous build removed a snapshot, and the removal isn't approved: a partial subset build that skipped
/// it shows it removed too, waiting for a review, rather than carrying the baseline as unchanged.
#[laravel::test]
async fn a_partial_subset_build_keeps_the_branchs_unreviewed_removal(app: Application) -> laravel::Result<()> {
    Box::pin(partial_subset_removal(app)).await
}

async fn partial_subset_removal(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (invoice, receipt) = ("invoices/a/invoice.png", "receipts/a/receipt.png");
    let on = |branch, commit, nonce| Run { name: "pdf", commit, branch, nonce };
    run(&app, &token, &on("main", "c1", "w1"), &[(invoice, RED), (receipt, RED)]).await;

    // #2 sends everything but the invoice: removed, waiting for review. #3 sends only the receipts group.
    let removing = run(&app, &token, &on("feature", "f1", "w2"), &[(receipt, RED)]).await;
    assert_eq!(removing["review_state"], "pending", "{removing}");
    let partial = subset(&app, &token, &on("feature", "f2", "w3"), &[(receipt, RED)]).await;
    assert_eq!((&partial["conclusion"], &partial["review_state"]), (&json!("changes"), &json!("pending")), "{partial}");
    let rows = app::domain::snapshots::of_build(build(3).await?.id).await?;
    let state = |name: &str| rows.iter().find(|s| s.name == name).map(|s| s.state.clone());
    assert_eq!((state(invoice).as_deref(), state(receipt).as_deref()), (Some("removed"), Some("unchanged")));
    let (status, conclusion, title) = check(3).await?;
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");

    // Rejected there (#3, the branch's last build), it stays rejected here.
    review(3, "reject").await?;
    let partial = subset(&app, &token, &on("feature", "f3", "w4"), &[(receipt, RED)]).await;
    assert_eq!(partial["review_state"], "rejected", "{partial}");
    Ok(())
}

/// A build concluding wakes the later subset builds of its branch that wait for it, except the one finalizing it right
/// now: that one processes itself next, rather than inside the other's conclusion.
#[laravel::test]
async fn a_concluded_build_wakes_the_builds_waiting_for_it_but_not_the_one_adopting_it(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(waking(app)).await
}

async fn waking(app: Application) -> laravel::Result<()> {
    use app::domain::reruns::{ready, started, wake_waiting};
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let on = |commit, nonce| Run { name: "pdf", commit, branch: "feature", nonce };
    main_baseline(&app, &token).await;

    // #2 concluded, pending. #3, a subset build, is finalized and waits (its job hasn't run).
    run(&app, &token, &on("f1", "w2"), &[("invoice.png", BLUE)]).await;
    send_with(&app, &token, &on("f2", "w3"), &[("invoice.png", BLUE)], json!({ "subset": true })).await;
    let (second, third) = (build(2).await?.id, build(3).await?.id);
    db::query!("UPDATE builds SET state = 'processing', finalized_at = now() WHERE id = {third}").update().await?;

    // While #3 is finalizing #2 (`ready`, before `started`), #2's conclusion doesn't run #3.
    assert!(!ready(third, second).await?, "#2 has concluded: nothing to queue");
    assert_eq!(wake_waiting(second).await?, 0);
    assert_eq!(build(3).await?.state, "processing");

    // Afterwards it does, and #3 is processed.
    started(third).await?;
    assert_eq!(wake_waiting(second).await?, 1);
    assert_eq!(build(3).await?.state, "completed");
    Ok(())
}

mod config;

/// A stacked pull request's build isn't superseded by a review of the pull request on top of it, approval or
/// rejection: a neutral "Superseded" check would pass it with changes nobody reviewed, a loosened visualci.yml among
/// them (sc-11034).
#[laravel::test]
async fn a_stacked_pull_requests_build_isnt_superseded_by_the_one_on_top(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let on = |branch, commit, nonce| Run { name: "pdf", commit, branch, nonce };
    main_baseline(&app, &token).await;
    // #2 loosens visualci.yml on feature; #3, a build on top of it with the settings put back, is approved.
    let id = send_with(&app, &token, &on("feature", "f1", "w2"), &[("invoice.png", BLUE)], loose_config()).await;
    let loosened = finalize(&app, &token, &id, false).await;
    assert_eq!(loosened["review_state"], "pending", "{loosened}");
    run(&app, &token, &on("feature-2", "g1", "w3"), &[("invoice.png", BLUE)]).await;
    review(3, "approve").await?;
    supersede(3, "f1").await?;
    assert_eq!(build(2).await?.review_state, "pending", "an approval on top doesn't settle it");
    // #4 changes the receipt on feature; #5, on top of it, is rejected
    run(&app, &token, &on("feature", "f2", "w4"), &[("invoice.png", BLUE), ("receipt.png", RED)]).await;
    run(&app, &token, &on("feature-3", "h1", "w5"), &[("invoice.png", BLUE), ("receipt.png", RED)]).await;
    review(5, "reject").await?;
    supersede(5, "f2").await?;
    assert_eq!(build(4).await?.review_state, "pending", "a rejection on top doesn't settle it either");
    let (status, conclusion, title) = check(4).await?;
    assert_ne!(conclusion.as_deref(), Some("neutral"), "{status} {title}");
    Ok(())
}

/// A follower moved on to a superseding build drops the warning naming the build it followed: its page names one.
#[test]
fn the_build_a_warning_says_this_build_follows_is_read_from_it() {
    assert_eq!(followed_in(&twin_warning(5)), Some(5));
    assert_eq!(followed_in(&covered_warning(12)), Some(12));
    assert_eq!(followed_in(&behind_warning(7)), Some(7));
    assert_eq!(followed_in("Build #5 used an old visualci.yml."), None);
    assert_eq!(followed_in(&format!("{} (again)", twin_warning(5))), None);
}
