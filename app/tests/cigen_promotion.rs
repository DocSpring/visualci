//! Promotion on merge in cigen's pass-record store (sc-9205, `forge::cigen_promotion`): a pull request merged into the
//! default branch has its passes copied into trusted when the merge commit's tree is the tree its runs tested. The
//! webhook delivery is signed here, and GitHub's commits are faked: the tested commit is [`SHA`] (the tokens'), and
//! the merge commit is [`MERGE`]. Jobs run inline, inside the delivery's request.

use crate::cigen_support::{Repo, SHA, configured, installed, key, passes, pull_request, push_main, record, repo};
use app::forge::cigen_promotion::PromoteCigenPasses;
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::http::client::HttpFake;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sha2::Sha256;

const SECRET: &str = "cigen-promotion-test";
const MERGE: &str = "abababababababababababababababababababab";
const TESTED_TREE: &str = "1111111111111111111111111111111111111111";

fn with_webhooks() -> Application {
    configured(&[("VISUALCI_GITHUB_WEBHOOK_SECRET", SECRET)])
}

fn with_three_passes_each() -> Application {
    configured(&[("VISUALCI_GITHUB_WEBHOOK_SECRET", SECRET), ("VISUALCI_CIGEN_PASSES_PER_OWNER", "3")])
}

/// GitHub's merged `pull_request` delivery for pull request 7 of `repo`, into `base` (the default branch is main).
fn merged(repo: Repo, base: &str) -> Value {
    json!({
        "action": "closed", "number": 7, "installation": { "id": repo.installation },
        "repository": { "id": repo.id, "full_name": "acme/site", "default_branch": "main" },
        "pull_request": { "number": 7, "merged": true, "merge_commit_sha": MERGE, "base": { "ref": base },
          "head": { "ref": "feature", "sha": SHA, "repo": { "full_name": "acme/site" } } },
    })
}

async fn deliver(app: &Application, event: &Value) -> TestResponse {
    let body = event.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    app.post("/webhooks/github")
        .header("x-github-event", "pull_request")
        .header("x-github-delivery", laravel::str::uuid7().to_string())
        .header("x-hub-signature-256", format!("sha256={}", hex::encode(mac.finalize().into_bytes())))
        .header("content-type", "application/json")
        .body(body)
        .await
}

/// GitHub through the owner's installation, showing the merge commit with tree `merged_tree` and the tested commit
/// with [`TESTED_TREE`].
async fn trees(repo: Repo, merged_tree: &str) -> laravel::Result<HttpFake> {
    let commit = |sha: &str| format!("api.github.com/repositories/{}/git/commits/{sha}", repo.id);
    Ok(installed(repo, true)
        .await?
        .with(&commit(MERGE), json!({ "sha": MERGE, "tree": { "sha": merged_tree } }))
        .with(&commit(SHA), json!({ "sha": SHA, "tree": { "sha": TESTED_TREE } })))
}

fn commit_asked(github: &HttpFake) -> usize {
    github.sent().iter().filter(|r| r.url().contains("/git/commits/")).count()
}

async fn trusted(repo: Repo) -> laravel::Result<Vec<(String, String, String)>> {
    Ok(passes(repo).await?.into_iter().filter(|p| p.0 == "trusted").map(|(_, k, sha, r)| (k, sha, r)).collect())
}

#[laravel::test(app = with_webhooks)]
async fn a_merge_of_the_tested_tree_makes_its_passes_trusted(app: Application) -> laravel::Result<()> {
    let r = repo();
    let github = trees(r, TESTED_TREE).await?;
    let (k1, k2) = (key("test", 1), key("lint", 2));
    for k in [&k1, &k2] {
        record(&app, &pull_request(r, 7), k).await.assert_status(201);
    }
    deliver(&app, &merged(r, "main")).await.assert_ok().assert_json_path("cigen_promotion", true);
    assert_eq!(commit_asked(&github), 2, "the merge commit and the one tested commit");
    let main = "refs/heads/main".to_string();
    assert_eq!(trusted(r).await?, vec![(k1.clone(), MERGE.into(), main.clone()), (k2.clone(), MERGE.into(), main)]);
    // A push to main finds them in trusted, with the run's link from the pull request's pass
    let answer = app
        .post("/cigen/v1/lookup")
        .header("authorization", format!("Bearer {}", push_main(r)))
        .json(json!({ "keys": [k1, k2] }))
        .await;
    answer.assert_ok();
    let passed = answer.json()["passed"].as_array().expect("passed").clone();
    assert_eq!(passed.len(), 2, "{passed:?}");
    assert!(passed.iter().all(|p| p["scope"] == "trusted" && p["sha"] == MERGE), "{passed:?}");
    assert_eq!(passed[0]["run_url"], json!("https://github.com/acme/site/actions/runs/99"));
    assert_eq!(passed[0]["cigen_version"], json!("0.4.0"));
    // Each copy names its repository for the account page, and its history says main recorded it (sc-9205)
    let id = r.id;
    let named: Vec<Option<String>> =
        db::query!("SELECT repository FROM cigen_passes WHERE repository_id = {id} AND scope = 'trusted' ORDER BY key")
            .select()
            .await?
            .iter()
            .map(|row| row.try_get("repository"))
            .collect::<laravel::Result<_>>()?;
    assert_eq!(named, vec![Some("acme/site".to_string()); 2]);
    let logged: Vec<String> = db::query!(
        "SELECT key FROM cigen_pass_events WHERE repository_id = {id} AND kind = 'recorded' AND scope = 'trusted' \
           AND sha = {MERGE} AND ref = 'refs/heads/main' ORDER BY key"
    )
    .select()
    .await?
    .iter()
    .map(|row| row.try_get("key"))
    .collect::<laravel::Result<_>>()?;
    assert_eq!(logged.len(), 2, "{logged:?}");
    Ok(())
}

#[laravel::test(app = with_webhooks)]
async fn nothing_is_promoted_when_main_moved_and_the_trees_differ(app: Application) -> laravel::Result<()> {
    let r = repo();
    let github = trees(r, "2222222222222222222222222222222222222222").await?;
    record(&app, &pull_request(r, 7), &key("test", 1)).await.assert_status(201);
    deliver(&app, &merged(r, "main")).await.assert_ok().assert_json_path("cigen_promotion", true);
    assert_eq!(commit_asked(&github), 2);
    assert_eq!(trusted(r).await?, vec![]);
    Ok(())
}

#[laravel::test(app = with_webhooks)]
async fn a_merge_into_another_branch_queues_nothing(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = trees(r, TESTED_TREE).await?;
    record(&app, &pull_request(r, 7), &key("test", 1)).await.assert_status(201);
    let jobs = laravel::queue::fake();
    deliver(&app, &merged(r, "release")).await.assert_ok().assert_json_path("cigen_promotion", false);
    jobs.assert_pushed_times::<PromoteCigenPasses>(0);
    Ok(())
}

#[laravel::test(app = with_webhooks)]
async fn a_live_trusted_pass_is_never_changed(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = trees(r, TESTED_TREE).await?;
    let (k1, k2) = (key("test", 1), key("lint", 2));
    record(&app, &push_main(r), &k1).await.assert_status(201);
    let before: Vec<_> = trusted(r).await?;
    for k in [&k1, &k2] {
        record(&app, &pull_request(r, 7), k).await.assert_status(201);
    }
    deliver(&app, &merged(r, "main")).await.assert_ok();
    // k1 stays main's own pass (the token's commit), and only k2 is copied
    let main = "refs/heads/main".to_string();
    assert_eq!(before, vec![(k1.clone(), SHA.into(), main.clone())]);
    assert_eq!(trusted(r).await?, vec![(k1, SHA.into(), main.clone()), (k2, MERGE.into(), main)]);
    Ok(())
}

#[laravel::test(app = with_three_passes_each)]
async fn promotion_holds_to_the_owner_s_cap(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = trees(r, TESTED_TREE).await?;
    for n in 1..=2 {
        record(&app, &pull_request(r, 7), &key("test", n)).await.assert_status(201);
    }
    deliver(&app, &merged(r, "main")).await.assert_ok();
    // Two passes held, a cap of three: one is copied
    assert_eq!(trusted(r).await?.len(), 1);
    assert_eq!(passes(r).await?.len(), 3);
    Ok(())
}

#[laravel::test(app = with_webhooks)]
async fn a_pull_request_without_passes_queues_nothing_and_asks_github_nothing(app: Application) -> laravel::Result<()> {
    let r = repo();
    let github = laravel::http::client::fake().prevent_stray_requests();
    // Pull request 8's passes aren't pull request 7's
    let other = r.id;
    laravel::db::query!(
        "INSERT INTO cigen_passes (repository_id, owner_id, scope, key, job, sha, ref) \
         VALUES ({other}, 1, 'refs/pull/8/merge', 'k', 'test', 'abc', 'refs/pull/8/merge')"
    )
    .insert()
    .await?;
    let jobs = laravel::queue::fake();
    deliver(&app, &merged(r, "main")).await.assert_ok().assert_json_path("cigen_promotion", false);
    jobs.assert_pushed_times::<PromoteCigenPasses>(0);
    github.assert_nothing_sent();
    Ok(())
}
