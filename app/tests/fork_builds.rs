//! `POST /api/v1/builds/fork` (sc-12111): a fork pull request's run, with no token, gets a pull request build once
//! GitHub confirms its claims, and a token for that build's uploads alone. GitHub is faked.

use crate::github_key::app_key;
use app::testing::fixtures;
use laravel::db;
use laravel::http::client::HttpFake;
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
        ])
        .create()
}

/// GitHub, where antvis/L7 (42) is public and someone's fork has pull request #7 open at [`SHA`], with run 99 in
/// progress; `run` changes the run's answer.
fn github(run: impl FnOnce(&mut Value)) -> HttpFake {
    let mut answer = json!({
        "repository": { "full_name": "antvis/L7" },
        "head_repository": { "full_name": "someone/L7" },
        "head_sha": SHA,
        "event": "pull_request",
        "status": "in_progress",
    });
    run(&mut answer);
    laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with(
            "api.github.com/repositories/42/pulls/7",
            json!({
                "state": "open",
                "head": { "sha": SHA, "label": "someone:setup", "repo": { "full_name": "someone/L7" } },
                "base": { "ref": "master" },
            }),
        )
        .with("api.github.com/repositories/42/actions/runs/99", answer)
        // A failed build's check
        .with("api.github.com/repositories/42/commits/*", json!({ "total_count": 0, "check_runs": [] }))
        .with("api.github.com/repositories/42/check-runs", json!({ "id": 1 }))
        // and its pull request comment
        .with("api.github.com/repositories/42/issues/7/comments?*", json!([]))
        .with("api.github.com/repositories/42/issues/7/comments", json!({ "id": 700 }))
        .with(
            "api.github.com/repositories/42",
            json!({ "full_name": "antvis/L7", "private": false, "visibility": "public" }),
        )
        .prevent_stray_requests()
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

/// A fork run's request. The fork's own options are all set aside: its nonce, ancestors, shards, subset and
/// environment are the server's to choose.
fn request(nonce: &str) -> Value {
    json!({
        "fork": { "repository": "antvis/L7", "pr_number": 7, "commit": SHA, "run_id": "99" },
        "build": {
            "commit": "ignored", "branch": "main", "pr_number": 1, "nonce": nonce,
            "config": { "ci_mode": "never-fail" }, "parent_commits": ["0000000000000000000000000000000000000001"],
            "shard_total": 9, "subset": true, "environment": "local-mac",
        },
    })
}

/// A build's state, by pid.
async fn state(pid: &str) -> laravel::Result<String> {
    let pid = pid.to_string();
    Ok(db::query!("SELECT state FROM builds WHERE pid = {pid}::uuid").scalar().await?.unwrap_or_default())
}

#[laravel::test(app = with_github)]
async fn a_fork_run_gets_a_pull_request_build_and_a_token_for_it_alone(app: Application) -> laravel::Result<()> {
    let project_id = project(true).await?;
    let _github = github(|_| {});
    let made = app.post("/api/v1/builds/fork").json(request("run-1")).await;
    made.assert_ok();
    let made = made.json().clone();
    let token = made["upload_token"].as_str().expect("a token").to_string();
    assert!(token.starts_with("vcf_"), "{token}");
    let pid = made["id"].as_str().unwrap().to_string();
    // GitHub's word for the commit, branch and pull request, not the request's; the fork's settings set aside
    let row = db::query!(
        "SELECT commit_sha, branch, pr_number, base_branch, config, from_fork, warnings, shard_total, subset, \
           environment FROM builds WHERE pid = {pid}::uuid"
    )
    .select()
    .await?
    .into_iter()
    .next()
    .expect("the build");
    assert_eq!(row.try_get::<String>("commit_sha")?, SHA);
    assert_eq!(row.try_get::<String>("branch")?, "someone:setup");
    assert_eq!(row.try_get::<Option<i32>>("pr_number")?, Some(7));
    assert_eq!(row.try_get::<Option<String>>("base_branch")?.as_deref(), Some("master"));
    assert_eq!(row.try_get::<Option<Value>>("config")?, None);
    assert!(row.try_get::<bool>("from_fork")?);
    assert!(row.try_get::<Value>("warnings")?.to_string().contains("base branch's settings apply"));
    assert_eq!(row.try_get::<i32>("shard_total")?, 1);
    assert!(!row.try_get::<bool>("subset")?);
    assert_eq!(row.try_get::<String>("environment")?, "ci");

    // The token: this build's routes, and nothing else
    let auth = format!("Bearer {token}");
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &auth).await.assert_ok();
    app.post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [] }))
        .await
        .assert_ok();
    let other: String = {
        let created = db::query!(
            "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, mode, shard_total, environment, \
               created_at, updated_at) \
             VALUES (gen_random_uuid(), {project_id}, 99, 'default', 'abc', 'main', 'ci', 1, 'ci', now(), now()) \
             RETURNING pid::text"
        );
        created.scalar().await?.unwrap()
    };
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
    app.post("/api/v1/versions")
        .header("authorization", &auth)
        .json(json!({ "version": "1.0.0", "commit": SHA }))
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

    // Anyone can make the same claims (they're public): a second claim for the run's build gets no token, and fails
    // the build, so a stranger can't take over a contributor's build or make its check pass
    let second = app.post("/api/v1/builds/fork").json(request("another-nonce")).await;
    second.assert_status(409);
    assert!(second.json().get("upload_token").is_none());
    assert_eq!(state(&pid).await?, "failed");
    // Its token only reads it now
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &auth).await.assert_ok();
    app.post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [] }))
        .await
        .assert_status(403);
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_fork_build_uses_only_the_base_branch_s_suites(app: Application) -> laravel::Result<()> {
    project(true).await?;
    let _github = github(|_| {});
    let mut named = request("run-1");
    named["build"]["name"] = json!("made-up");
    let refused = app.post("/api/v1/builds/fork").json(named).await;
    refused.assert_status(422);
    assert!(refused.text().contains("no suite named"), "{}", refused.text());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_fork_build_spends_only_the_open_source_pool(app: Application) -> laravel::Result<()> {
    let project_id = project(true).await?;
    let _github = github(|_| {});
    // The pool is used up this month, and the organization has credits of its own
    let org: i64 = db::query!("SELECT organization_id FROM projects WHERE id = {project_id}").scalar().await?.unwrap();
    let pool = app::domain::credits::OPEN_SOURCE_POOL;
    let when = laravel::now().timestamp();
    db::query!(
        "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, open_source_credits, created_at) \
         VALUES ({org}, -{pool}, 0, 'build', {pool}, {when})"
    )
    .insert()
    .await?;
    db::query!("UPDATE organizations SET credits_balance = 50000 WHERE id = {org}").update().await?;
    let made = app.post("/api/v1/builds/fork").json(request("run-1")).await;
    made.assert_ok();
    let (pid, token) = (made.json()["id"].as_str().unwrap().to_string(), made.json()["upload_token"].clone());
    let auth = format!("Bearer {}", token.as_str().unwrap());
    app.post(format!("/api/v1/builds/{pid}/finalize"))
        .header("authorization", &auth)
        .json(json!({ "allow_empty": true }))
        .await;
    // Finalizing finds it out of credits at once: the pool is all it had, and no pack is bought for it
    let row = db::query!("SELECT state, error FROM builds WHERE pid = {pid}::uuid").select().await?.into_iter().next();
    let row = row.expect("the build");
    let (state, error) = (row.try_get::<String>("state")?, row.try_get::<Option<String>>("error")?);
    assert_eq!(state, "failed", "{error:?}");
    assert!(error.as_deref().unwrap_or_default().contains("open source pool"), "{error:?}");
    let balance: i64 =
        db::query!("SELECT credits_balance FROM organizations WHERE id = {org}").scalar().await?.unwrap();
    assert_eq!(balance, 50000, "the organization's own credits are untouched");
    Ok(())
}

#[laravel::test(app = with_github)]
async fn only_open_source_projects_take_fork_builds(app: Application) -> laravel::Result<()> {
    project(false).await?;
    let _github = github(|_| {});
    let refused = app.post("/api/v1/builds/fork").json(request("run-1")).await;
    refused.assert_status(403);
    assert!(refused.text().contains("open-source projects"), "{}", refused.text());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_run_github_doesnt_confirm_is_refused(app: Application) -> laravel::Result<()> {
    project(true).await?;
    {
        let _github = github(|run| run["status"] = json!("completed"));
        app.post("/api/v1/builds/fork").json(request("run-1")).await.assert_status(403);
    }
    {
        let _github = github(|run| run["head_repository"]["full_name"] = json!("attacker/L7"));
        app.post("/api/v1/builds/fork").json(request("run-1")).await.assert_status(403);
    }
    let count: i64 = db::query!("SELECT count(*) FROM builds WHERE from_fork").scalar().await?.unwrap();
    assert_eq!(count, 0);
    // Two refusals from this address: its claims aren't checked with GitHub again this hour, true or not
    let _github = github(|_| {});
    let limited = app.post("/api/v1/builds/fork").json(request("run-1")).await;
    limited.assert_status(429);
    assert!(limited.text().contains("refused from this address"), "{}", limited.text());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_build_someone_s_token_made_is_never_handed_to_a_fork(app: Application) -> laravel::Result<()> {
    let project_id = project(true).await?;
    let _github = github(|_| {});
    // A project token's build that took a fork build's nonce
    let nonce = format!("fork:antvis/l7#7:{SHA}:99:default");
    db::query!(
        "INSERT INTO builds (pid, project_id, number, name, nonce, commit_sha, branch, mode, shard_total, environment, \
           created_at, updated_at) \
         VALUES (gen_random_uuid(), {project_id}, 1, 'default', {nonce}, {SHA}, 'main', 'ci', 1, 'ci', now(), now())"
    )
    .insert()
    .await?;
    app.post("/api/v1/builds/fork").json(request("run-1")).await.assert_status(409);
    // And a build the project's own token made is never failed by a fork's claim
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
    let _github = github(|_| {});
    // Every request for the pull request counts, made or refused as a second claim
    for n in 0..3 {
        let status = app.post("/api/v1/builds/fork").json(request(&format!("run-{n}"))).await.status();
        assert_ne!(status, 429, "request {n}");
    }
    let limited = app.post("/api/v1/builds/fork").json(request("run-3")).await;
    limited.assert_status(429);
    assert!(limited.text().contains("for this pull request"), "{}", limited.text());
    Ok(())
}
