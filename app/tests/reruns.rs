//! Reruns of only the failed jobs (sc-9044): a CI build of a suite that was sent no snapshots, on a commit an earlier
//! build of that suite already compared, shows that build's result instead of failing as empty.

use app::domain::builds::EMPTY_BUILD;
use app::domain::reruns::{covered_warning, twin_warning};
use app::models::{Build, Organization, Project};
use app::testing::fixtures;
use laravel::db;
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
    let auth = format!("Bearer {token}");
    let build = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({
            "commit": run.commit, "branch": run.branch, "parent_commits": ["c0"], "name": run.name, "nonce": run.nonce
        }))
        .await;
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
    assert!(title.starts_with("1 changes waiting for review"), "{title}");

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

    // #1 was given up on at the hour, and #3 closed when its GitHub Actions run failed: their empty reruns, #2 and #4,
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
