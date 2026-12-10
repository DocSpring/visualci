//! `POST /api/v1/builds/fork` (sc-12111): a fork pull request's run, with no token, proves a claim is its own (an
//! artifact named by the server's challenge), then gets a pull request build and a token for that build's uploads
//! alone. GitHub is faked.

use crate::github_key::app_key;
use app::models::{Build, Project};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client::HttpFake;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn with_github() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITHUB_APP_ID", "1"),
            ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key()),
            ("VISUALCI_FORK_BUILDS_PER_PULL_REQUEST", "3"),
            ("VISUALCI_FORK_BUILD_REFUSALS_PER_ADDRESS", "2"),
            ("VISUALCI_FORK_BUILD_SNAPSHOTS", "2"),
            ("VISUALCI_FORK_BUILD_CHECKS_PER_REPOSITORY", "6"),
            ("VISUALCI_FORK_BUILD_CHECKS_PER_INSTALLATION", "8"),
            ("VISUALCI_FORK_BUILDS_PER_ORGANIZATION_MONTH", "15"),
            ("VISUALCI_FORK_BUILDS_PER_AUTHOR_MONTH", "4"),
        ])
        .create()
}

/// GitHub, where antvis/L7 (42) is public and someone's fork has pull request #7 open at [`SHA`], with run 99 in
/// progress listing the artifacts `artifacts`; `run` changes the run's answer.
fn github_with(artifacts: &[&str], run: impl FnOnce(&mut Value)) -> HttpFake {
    let mut answer = json!({
        "repository": { "full_name": "antvis/L7" },
        "head_repository": { "full_name": "someone/L7" },
        "head_sha": SHA,
        "event": "pull_request",
        "status": "in_progress",
        "run_attempt": 1,
        "html_url": "https://github.com/antvis/L7/actions/runs/99",
    });
    run(&mut answer);
    let listed: Vec<Value> = artifacts.iter().map(|n| json!({ "name": n, "expired": false })).collect();
    laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with(
            "api.github.com/repositories/42/pulls/7",
            json!({
                "state": "open",
                "user": { "login": "someone", "id": 555 },
                "head": { "sha": SHA, "label": "someone:setup", "repo": { "full_name": "someone/L7", "id": 777 } },
                "base": { "ref": "master" },
            }),
        )
        .with("api.github.com/repositories/42/actions/runs/99/artifacts*", json!({ "artifacts": listed }))
        .with("api.github.com/repositories/42/actions/runs/99", answer)
        // A build's check and pull request comment
        .with("api.github.com/repositories/42/commits/*", json!({ "total_count": 0, "check_runs": [] }))
        .with("api.github.com/repositories/42/check-runs*", json!({ "id": 1 }))
        .with("api.github.com/repositories/42/issues/7/comments?*", json!([]))
        .with("api.github.com/repositories/42/issues/7/comments", json!({ "id": 700 }))
        .with(
            "api.github.com/repositories/42",
            json!({ "full_name": "antvis/L7", "private": false, "visibility": "public" }),
        )
        .prevent_stray_requests()
}

fn github(run: impl FnOnce(&mut Value)) -> HttpFake {
    github_with(&[], run)
}

/// antvis/L7's project, linked through installation 7; open source when `open_source`.
async fn project(open_source: bool) -> laravel::Result<i64> {
    let org = fixtures::organization(&format!("antvis-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "l7").await?;
    let id = project.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/antvis/L7', repository_id = '42', \
           forge_installation = '7', public = true, open_source = {open_source} WHERE id = {id}"
    )
    .update()
    .await?;
    Ok(id)
}

/// A fork run's request, with `proof` once it has one. The fork's own options are all set aside: its nonce,
/// ancestors, shards, subset and environment are the server's to choose.
fn request(proof: Option<&str>) -> Value {
    json!({
        "fork": { "repository": "antvis/L7", "pr_number": 7, "commit": SHA, "run_id": "99", "proof": proof },
        "build": {
            "commit": "ignored", "branch": "main", "pr_number": 1, "nonce": "the-fork-s-own",
            "config": { "ci_mode": "never-fail" }, "parent_commits": ["0000000000000000000000000000000000000001"],
            "shard_total": 9, "subset": true, "environment": "local-mac",
        },
    })
}

/// The first call for a run attempt: the challenge and the artifact it names.
async fn challenge(app: &Application, attempt: u64) -> (String, String) {
    let _github = github(|r| r["run_attempt"] = json!(attempt));
    let answer = app.post("/api/v1/builds/fork").json(request(None)).await;
    answer.assert_ok();
    let prove = answer.json()["prove"].clone();
    (prove["challenge"].as_str().unwrap().to_string(), prove["artifact"].as_str().unwrap().to_string())
}

/// Both calls for a run attempt, with the run uploading its artifact between them: the build's pid and its token.
async fn made(app: &Application, attempt: u64) -> (String, String) {
    let (challenge, artifact) = challenge(app, attempt).await;
    let _github = github_with(&[&artifact], |r| r["run_attempt"] = json!(attempt));
    let answer = app.post("/api/v1/builds/fork").json(request(Some(&challenge))).await;
    answer.assert_ok();
    let json = answer.json();
    (json["id"].as_str().unwrap().to_string(), json["upload_token"].as_str().expect("a token").to_string())
}

/// The build with this pid.
async fn build(pid: &str) -> laravel::Result<Build> {
    let pid = pid.to_string();
    let id: i64 = db::query!("SELECT id FROM builds WHERE pid = {pid}::uuid").scalar().await?.expect("the build");
    Build::find_or_fail(id).await
}

fn snapshots(names: &[&str]) -> Value {
    let list: Vec<Value> = names
        .iter()
        .map(|n| {
            json!({
                "name": n, "platform": "chrome", "kind": "image", "fingerprint": "b".repeat(64),
                "sha256": "a".repeat(64), "size": 10, "content_type": "image/png",
            })
        })
        .collect();
    json!({ "snapshots": list })
}

#[laravel::test(app = with_github)]
async fn a_fork_run_proves_its_claim_then_gets_a_build_and_a_token_for_it_alone(
    app: Application,
) -> laravel::Result<()> {
    let project_id = project(true).await?;
    // The first call makes nothing: it hands out a challenge, and the artifact's (public) name doesn't give it away
    let (challenge, artifact) = challenge(&app, 1).await;
    assert!(artifact.starts_with("visualci-proof-") && !artifact.contains(&challenge), "{artifact}");
    let none: i64 = db::query!("SELECT count(*) FROM builds WHERE from_fork").scalar().await?.unwrap();
    assert_eq!(none, 0);
    // Until GitHub lists the artifact on the run, the challenge proves nothing
    {
        let _github = github(|_| {});
        let early = app.post("/api/v1/builds/fork").json(request(Some(&challenge))).await;
        early.assert_status(409);
        assert!(early.text().contains("doesn't list the artifact"), "{}", early.text());
    }
    // Presenting the artifact's name instead of the challenge proves nothing either
    {
        let _github = github_with(&[&artifact], |_| {});
        app.post("/api/v1/builds/fork").json(request(Some(&artifact))).await.assert_status(403);
    }
    let _github = github_with(&[&artifact], |_| {});
    let answer = app.post("/api/v1/builds/fork").json(request(Some(&challenge))).await;
    answer.assert_ok();
    let made = answer.json().clone();
    let token = made["upload_token"].as_str().expect("a token").to_string();
    assert!(token.starts_with("vcf_"), "{token}");
    let pid = made["id"].as_str().unwrap().to_string();
    // GitHub's word for the commit, branch and pull request, not the request's; the fork's settings set aside
    let row = build(&pid).await?;
    assert_eq!(row.commit_sha, SHA);
    assert_eq!(row.branch, "someone:setup");
    assert_eq!(row.pr_number, Some(7));
    assert_eq!(row.base_branch.as_deref(), Some("master"));
    assert_eq!(row.config, None);
    assert!(row.from_fork);
    assert!(row.warnings.to_string().contains("base branch's settings apply"));
    assert_eq!(row.shard_total, 1);
    assert!(!row.subset);
    assert_eq!(row.environment, "ci");
    let parents: Vec<String> = row.parent_commits.0.clone();
    assert!(parents.is_empty(), "{parents:?}");

    // The token: this build's routes, and nothing else
    let auth = format!("Bearer {token}");
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &auth).await.assert_ok();
    app.post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [] }))
        .await
        .assert_ok();
    let other: String = db::query!(
        "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, mode, shard_total, environment, \
           created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 99, 'default', 'abc', 'main', 'ci', 1, 'ci', now(), now()) \
         RETURNING pid::text"
    )
    .scalar()
    .await?
    .unwrap();
    app.get(format!("/api/v1/builds/{other}")).header("authorization", &auth).await.assert_status(404);
    app.post(format!("/api/v1/builds/{other}/finalize"))
        .header("authorization", &auth)
        .json(json!({}))
        .await
        .assert_status(404);
    app.post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": "a", "branch": "b" }))
        .await
        .assert_status(401);
    app.post(format!("/api/v1/builds/{pid}/retry"))
        .header("authorization", &auth)
        .json(json!({}))
        .await
        .assert_status(401);
    // A token that isn't one, or one for another build with its signature moved over
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", "Bearer vcf_nonsense").await.assert_status(401);
    let (_, signature) = token.rsplit_once('.').unwrap();
    let forged = format!("Bearer vcf_1.9999999999.{signature}");
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &forged).await.assert_status(401);

    // Anyone else claiming the run (its claims are public) is refused, and the build is left as it is
    let again = app.post("/api/v1/builds/fork").json(request(Some(&challenge))).await;
    again.assert_status(403);
    assert!(again.json().get("upload_token").is_none());
    app.post("/api/v1/builds/fork").json(request(None)).await.assert_status(409);
    assert_eq!(build(&pid).await?.state, "receiving");
    // Once it isn't receiving, its token only reads it
    app.post(format!("/api/v1/builds/{pid}/abort")).header("authorization", &auth).json(json!({})).await.assert_ok();
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &auth).await.assert_ok();
    app.post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [] }))
        .await
        .assert_status(403);
    Ok(())
}

/// On a thread with 4 MiB of stack: in a debug build, finalizing compares the build, posts its check and comments on
/// the pull request inside the request (the tests' queue is synchronous), deeper than a test thread's 2 MiB. In
/// production a queue worker does that part.
#[test]
fn an_unchanged_fork_build_waits_for_a_person_s_review() {
    const NAME: &str = "an_unchanged_fork_build_waits_for_a_person_s_review";
    std::thread::Builder::new()
        .name(format!("fork_builds::{NAME}"))
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            // What #[laravel::test(app = with_github)] does, on this thread
            laravel::testing::__run(async {
                let app = with_github();
                laravel::testing::__seed_test(&app, &format!("{}::{NAME}", module_path!()));
                app.scope(async || waits_for_review(app.clone()).await).await
            })
        })
        .expect("the test's thread starts")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        .expect("the test passes");
}

async fn waits_for_review(app: Application) -> laravel::Result<()> {
    project(true).await?;
    let (pid, token) = made(&app, 1).await;
    let _github = github(|_| {});
    app.post(format!("/api/v1/builds/{pid}/finalize"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "allow_empty": true }))
        .await
        .assert_ok();
    let made = build(&pid).await?;
    assert_eq!(made.review_state, "pending", "{:?} {:?}", made.state, made.error);
    let project = Project::find(made.project_id).await?.expect("the project");
    let (status, conclusion, title) = app::forge::checks::check_state(&made, &project, None);
    assert_eq!((status.as_str(), conclusion), ("in_progress", None), "{title}");
    assert!(title.starts_with("From a fork: waiting for review"), "{title}");
    // A person approves it like any other build, though nothing changed, and its check passes
    let via = app::domain::reviews::Via::default();
    let approved = Box::pin(app::domain::reviews::review(made, None, &via, "approve", None, None)).await?;
    let approved = approved.expect("approved");
    assert_eq!(approved.review_state, "approved");
    let (status, conclusion, title) = app::forge::checks::check_state(&approved, &project, None);
    assert_eq!((status.as_str(), conclusion.as_deref()), ("completed", Some("success")), "{title}");
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_re_run_gets_its_own_build(app: Application) -> laravel::Result<()> {
    project(true).await?;
    // GitHub's re-run keeps the run's id; its attempt is the run record's, not the request's
    let (first, _) = made(&app, 1).await;
    let (second, _) = made(&app, 2).await;
    assert_ne!(first, second);
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_fork_build_takes_a_capped_number_of_snapshots(app: Application) -> laravel::Result<()> {
    project(true).await?;
    let (pid, token) = made(&app, 1).await;
    let (auth, url) = (format!("Bearer {token}"), format!("/api/v1/builds/{pid}/snapshots"));
    // The whole batch is counted before anything is written
    let over = app.post(&url).header("authorization", &auth).json(snapshots(&["a", "b", "c"])).await;
    assert!(over.text().contains("at most 2 snapshots"), "{}", over.text());
    let id = build(&pid).await?.id;
    let count: i64 = db::query!("SELECT count(*) FROM snapshots WHERE build_id = {id}").scalar().await?.unwrap();
    assert_eq!(count, 0);
    // The refused batch gave its places back, and the same batch sent again (a retry) is counted once
    app.post(&url).header("authorization", &auth).json(snapshots(&["a", "b"])).await.assert_ok();
    app.post(&url).header("authorization", &auth).json(snapshots(&["a", "b"])).await.assert_ok();
    let over = app.post(&url).header("authorization", &auth).json(snapshots(&["c"])).await;
    assert!(over.text().contains("at most 2 snapshots"), "{}", over.text());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_fork_build_uses_only_the_base_branch_s_suites(app: Application) -> laravel::Result<()> {
    project(true).await?;
    let _github = github(|_| {});
    let mut named = request(None);
    named["build"]["name"] = json!("made-up");
    let refused = app.post("/api/v1/builds/fork").json(named).await;
    refused.assert_status(422);
    assert!(refused.text().contains("no suite named"), "{}", refused.text());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn fork_builds_spend_only_their_share_of_the_open_source_pool(app: Application) -> laravel::Result<()> {
    let project_id = project(true).await?;
    // This fork has used its part of the forks' share this month (the pool and the share have plenty left), and the
    // organization has credits of its own
    let org: i64 = db::query!("SELECT organization_id FROM projects WHERE id = {project_id}").scalar().await?.unwrap();
    let share = app::domain::credits::FORK_SHARE_PER_FORK;
    let info = json!({ "head_repository": "someone/l7", "head_repository_id": "777" });
    let earlier: i64 = db::query!(
        "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, mode, shard_total, environment, \
           from_fork, environment_info, created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 50, 'default', 'abc', 'x:y', 'ci', 1, 'ci', true, \
           {info}, now(), now()) \
         RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let (spent, at) = (-share, laravel::now());
    db::query!(
        "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, open_source_credits, build_id, \
           created_at) \
         VALUES ({org}, {spent}, 0, 'build', {share}, {earlier}, {at})"
    )
    .insert()
    .await?;
    db::query!("UPDATE organizations SET credits_balance = 50000 WHERE id = {org}").update().await?;
    let (pid, token) = made(&app, 1).await;
    let _github = github(|_| {});
    app.post(format!("/api/v1/builds/{pid}/finalize"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "allow_empty": true }))
        .await
        .assert_ok();
    // Finalizing finds it out of credits at once: its share is all it had, and the organization's credits stay put
    let made = build(&pid).await?;
    assert_eq!(made.state, "failed", "{:?}", made.error);
    assert!(made.error.as_deref().unwrap_or_default().contains("open source pool"), "{:?}", made.error);
    let balance: i64 =
        db::query!("SELECT credits_balance FROM organizations WHERE id = {org}").scalar().await?.unwrap();
    assert_eq!(balance, 50000, "the organization's own credits are untouched");
    Ok(())
}

#[laravel::test(app = with_github)]
async fn only_open_source_projects_take_fork_builds(app: Application) -> laravel::Result<()> {
    project(false).await?;
    let _github = github(|_| {});
    let refused = app.post("/api/v1/builds/fork").json(request(None)).await;
    refused.assert_status(403);
    assert!(refused.text().contains("open-source projects"), "{}", refused.text());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_run_github_doesnt_confirm_is_refused(app: Application) -> laravel::Result<()> {
    project(true).await?;
    {
        let _github = github(|run| run["status"] = json!("completed"));
        app.post("/api/v1/builds/fork").json(request(None)).await.assert_status(403);
    }
    {
        let _github = github(|run| run["head_repository"]["full_name"] = json!("attacker/L7"));
        app.post("/api/v1/builds/fork").json(request(None)).await.assert_status(403);
    }
    // Two refusals from this address: its claims aren't checked with GitHub again this hour, true or not
    let _github = github(|_| {});
    let limited = app.post("/api/v1/builds/fork").json(request(None)).await;
    limited.assert_status(429);
    assert!(limited.text().contains("refused from this address"), "{}", limited.text());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn confirmed_claims_never_count_as_refusals(app: Application) -> laravel::Result<()> {
    project(true).await?;
    // Each check reserves a refusal and gives it back once GitHub confirms the claim: five challenges, two allowed
    for attempt in 1..=5 {
        challenge(&app, attempt).await;
    }
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_build_someone_s_token_made_is_never_handed_to_a_fork(app: Application) -> laravel::Result<()> {
    let project_id = project(true).await?;
    let _github = github(|_| {});
    // A project token's build that took a fork build's nonce
    let nonce = format!("fork:antvis/l7#7:{SHA}:99.1:default");
    db::query!(
        "INSERT INTO builds (pid, project_id, number, name, nonce, commit_sha, branch, mode, shard_total, environment, \
           created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 1, 'default', {nonce}, {SHA}, 'main', 'ci', 1, 'ci', now(), now())"
    )
    .insert()
    .await?;
    app.post("/api/v1/builds/fork").json(request(None)).await.assert_status(409);
    let state: String = db::query!("SELECT state FROM builds WHERE nonce = {nonce} AND project_id = {project_id}")
        .scalar()
        .await?
        .unwrap();
    assert_eq!(state, "receiving");
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_pull_request_s_fork_builds_are_limited(app: Application) -> laravel::Result<()> {
    project(true).await?;
    // Only builds about to be made count (three a pull request an hour here), not challenges
    for attempt in 1..=3 {
        made(&app, attempt).await;
    }
    let (challenge, artifact) = challenge(&app, 4).await;
    let _github = github_with(&[&artifact], |r| r["run_attempt"] = json!(4));
    let limited = app.post("/api/v1/builds/fork").json(request(Some(&challenge))).await;
    limited.assert_status(429);
    assert!(limited.text().contains("for this pull request"), "{}", limited.text());
    Ok(())
}

/// `count` earlier fork builds in the project, from the head repository with GitHub id `head` (named `name` then) by
/// the author with id `author`.
async fn earlier_fork_builds(project_id: i64, count: i32, head: &str, name: &str, author: &str) -> laravel::Result<()> {
    let info = json!({ "head_repository": name, "head_repository_id": head, "pull_request_author_id": author });
    for n in 0..count {
        let number = 500 + n;
        db::query!(
            "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, mode, shard_total, environment, \
               from_fork, environment_info, created_at, updated_at) \
             VALUES (gen_random_uuid(), {project_id}, {number}, 'default', 'abc', 'x:y', 'ci', 1, 'ci', true, {info}, \
               now(), now())"
        )
        .insert()
        .await?;
    }
    Ok(())
}

/// The second call for a run attempt, once the run has its artifact.
async fn prove(app: &Application, attempt: u64) -> TestResponse {
    let (challenge, artifact) = challenge(app, attempt).await;
    let _github = github_with(&[&artifact], |r| r["run_attempt"] = json!(attempt));
    app.post("/api/v1/builds/fork").json(request(Some(&challenge))).await
}

#[laravel::test(app = with_github)]
async fn one_fork_or_author_cant_use_up_an_organization_s_fork_builds(app: Application) -> laravel::Result<()> {
    let project_id = project(true).await?;
    // A fifth of the organization's 15 a month for one fork: the fork (GitHub's 777) made 3 before it was renamed
    earlier_fork_builds(project_id, 3, "777", "renamed/l7", "111").await?;
    let refused = prove(&app, 1).await;
    refused.assert_status(429);
    assert!(refused.text().contains("this fork has had"), "{}", refused.text());
    // 4 a month for one author, from whichever fork
    db::query!("DELETE FROM builds WHERE project_id = {project_id} AND from_fork").delete().await?;
    earlier_fork_builds(project_id, 4, "888", "elsewhere/l7", "555").await?;
    let refused = prove(&app, 2).await;
    refused.assert_status(429);
    assert!(refused.text().contains("this pull request's author has had"), "{}", refused.text());
    Ok(())
}

/// A first claim for run `run` of `repository`, from 10.0.0.`host`.
async fn first_claim(app: &Application, repository: &str, run: u32, host: u8) -> TestResponse {
    let mut claim = request(None);
    claim["fork"]["repository"] = json!(repository);
    claim["fork"]["run_id"] = json!(run.to_string());
    app.post("/api/v1/builds/fork").with_ip([10, 0, 0, host]).json(claim).await
}

#[laravel::test(app = with_github)]
async fn first_claims_are_limited_before_github_is_asked(app: Application) -> laravel::Result<()> {
    project(true).await?;
    // GitHub answers none of these (no such runs): only the limits before it are at stake
    let _github = github(|_| {});
    let not_limited = |r: &TestResponse| assert_ne!(r.status(), 429, "{}", r.text());
    // One address takes a tenth of the repository's six an hour (one), and a run counts once, however often it's claimed
    not_limited(&first_claim(&app, "antvis/L7", 1, 1).await);
    not_limited(&first_claim(&app, "antvis/L7", 1, 1).await);
    let limited = first_claim(&app, "antvis/L7", 2, 1).await;
    limited.assert_status(429);
    assert!(limited.text().contains("checked from this address"), "{}", limited.text());
    // Five more addresses reach the repository's six; a seventh is refused
    for host in 2..=6 {
        not_limited(&first_claim(&app, "antvis/L7", u32::from(host) + 10, host).await);
    }
    let limited = first_claim(&app, "antvis/L7", 20, 7).await;
    limited.assert_status(429);
    assert!(limited.text().contains("checked for this repository"), "{}", limited.text());
    // Another repository on the same installation: two more reach the installation's eight
    let org = fixtures::organization("antvis-g2").await?;
    let other = fixtures::project(&org, "g2").await?.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/antvis/G2', repository_id = '43', \
           forge_installation = '7', public = true, open_source = true WHERE id = {other}"
    )
    .update()
    .await?;
    not_limited(&first_claim(&app, "antvis/G2", 30, 8).await);
    not_limited(&first_claim(&app, "antvis/G2", 31, 9).await);
    let limited = first_claim(&app, "antvis/G2", 32, 10).await;
    limited.assert_status(429);
    assert!(limited.text().contains("installation"), "{}", limited.text());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_run_github_doesnt_have_is_remembered(app: Application) -> laravel::Result<()> {
    project(true).await?;
    {
        let missing = laravel::http::client::response().status(404).json(json!({ "message": "Not Found" }));
        let _github = github(|_| {}).with("api.github.com/repositories/42/actions/runs/4242", missing);
        first_claim(&app, "antvis/L7", 4242, 1).await.assert_status(403);
    }
    // Asked again within minutes: refused without GitHub (nothing here would answer)
    let _nothing = laravel::http::client::fake().prevent_stray_requests();
    let again = first_claim(&app, "antvis/L7", 4242, 2).await;
    again.assert_status(403);
    assert!(again.text().contains("no run 4242"), "{}", again.text());
    Ok(())
}

/// A from_fork build's snapshot cap set to 1500.
fn with_a_large_cap() -> Application {
    app::testing::configure().with_envs([("VISUALCI_FORK_BUILD_SNAPSHOTS", "1500")]).create()
}

fn params(prefix: &str, n: usize) -> Vec<app::domain::snapshots::SnapshotParams> {
    let list: Vec<Value> = (0..n)
        .map(|i| {
            json!({
                "name": format!("{prefix}/{i}"), "platform": "chrome", "kind": "image", "fingerprint": "b".repeat(64),
                "sha256": "a".repeat(64), "size": 10, "content_type": "image/png",
            })
        })
        .collect();
    serde_json::from_value(Value::Array(list)).expect("snapshot params")
}

#[laravel::test(app = with_a_large_cap)]
async fn copies_of_a_batch_sent_at_once_are_counted_once(app: Application) -> laravel::Result<()> {
    let _ = app;
    let project_id = project(true).await?;
    let id: i64 = db::query!(
        "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, mode, shard_total, environment, \
           from_fork, created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 1, 'default', {SHA}, 'x:y', 'ci', 1, 'ci', true, now(), now()) \
         RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let build = Build::find_or_fail(id).await?;
    let reserve = app::forge::fork_uploads::reserve_snapshots;
    // 400 of the 1500 are taken, so one 1,000-snapshot batch fits; 20 copies of it are sent at once
    assert!(reserve(&build, &params("earlier", 400)).await?.is_ok());
    let batch = params("web", 1000);
    let answers = futures_util::future::join_all((0..20).map(|_| Box::pin(reserve(&build, &batch)))).await;
    let let_through = answers.into_iter().filter(|a| matches!(a, Ok(Ok(())))).count();
    assert!(let_through >= 1, "the batch fits once");
    let reserved: Option<i64> = laravel::cache::get(&format!("fork-snapshots:{id}")).await?;
    assert_eq!(reserved, Some(1400), "every copy after the first is counted once, as one batch");
    // Nothing more fits
    assert!(reserve(&build, &params("more", 101)).await?.is_err());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn github_failing_never_counts_as_a_refusal(app: Application) -> laravel::Result<()> {
    project(true).await?;
    // GitHub answers nothing three times (the refusal limit is two), then the claim goes through
    {
        let _nothing = laravel::http::client::fake().prevent_stray_requests();
        for _ in 0..3 {
            let failed = app.post("/api/v1/builds/fork").json(request(None)).await;
            assert_ne!(failed.status(), 429, "{}", failed.text());
        }
    }
    challenge(&app, 1).await;
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_fork_build_following_an_auto_approved_build_still_waits_for_review(app: Application) -> laravel::Result<()> {
    let _ = app;
    let project_id = project(true).await?;
    // A workflow_run build of the same commit that had nothing to review, and a fork build that follows it
    let earlier: i64 = db::query!(
        "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, mode, shard_total, environment, state, \
           conclusion, review_state, created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 1, 'default', {SHA}, 'someone:setup', 'ci', 1, 'ci', 'completed', \
           'unchanged', 'auto_approved', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let fork: i64 = db::query!(
        "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, mode, shard_total, environment, state, \
           from_fork, created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 2, 'default', {SHA}, 'someone:setup', 'ci', 1, 'ci', 'processing', \
           true, now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let earlier = Build::find_or_fail(earlier).await?;
    let _github = github(|_| {});
    assert!(app::domain::reruns::mirror(fork, &earlier).await?);
    let followed = Build::find_or_fail(fork).await?;
    assert_eq!(followed.conclusion.as_deref(), Some("unchanged"));
    assert_eq!(followed.review_state, "pending");
    Ok(())
}
