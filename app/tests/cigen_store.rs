//! cigen's pass-record store (sc-9205): `POST /cigen/v1/lookup` and `/cigen/v1/record` on the API host, as cigen's
//! protocol (its `internal_docs/DIRECTION.md`) and its reference store's cases (`crates/passstore/tests`) say. GitHub (its
//! JWKS and API) is faked, and the ID tokens are signed here with a key made for the run. Each test uses repository and
//! owner ids of its own, so tests share nothing.

use crate::cigen_support::{
    JWKS_URL, Repo, SHA, claims, github_through, installed, jwks, key, pull_request, push_main, repo, signed, token,
    with_few_calls, with_few_tokenless_lookups, with_github, with_two_passes_each, without_our_installation,
};
use crate::github_key::{app_key, stranger_key};
use app::forge::github_oidc::DEFAULT_AUDIENCE;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

async fn record(app: &Application, token: &str, key: &str) -> laravel::testing::TestResponse {
    app.post("/cigen/v1/record")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({
            "key": key, "job": "test", "sha": "f".repeat(40), "ref": "refs/heads/elsewhere",
            "run_url": "https://github.com/acme/site/actions/runs/99", "run_attempt": "1", "cigen_version": "0.4.0",
        }))
        .await
}

async fn lookup(app: &Application, token: &str, keys: &[String]) -> laravel::testing::TestResponse {
    app.post("/cigen/v1/lookup").header("authorization", format!("Bearer {token}")).json(json!({ "keys": keys })).await
}

/// The keys a lookup found, with the scope each came from.
async fn found(app: &Application, token: &str, keys: &[String]) -> Vec<(String, String)> {
    let answer = lookup(app, token, keys).await;
    answer.assert_ok();
    answer.json()["passed"]
        .as_array()
        .expect("passed")
        .iter()
        .map(|p| (p["key"].as_str().unwrap().to_string(), p["scope"].as_str().unwrap().to_string()))
        .collect()
}

fn says(answer: &laravel::testing::TestResponse, status: u16, text: &str) {
    answer.assert_status(status);
    assert!(answer.text().contains(text), "expected {text:?} in {}", answer.text());
}

async fn passes(repo: Repo) -> laravel::Result<Vec<(String, String, String, String)>> {
    let id = repo.id;
    let rows = db::query!("SELECT scope, key, sha, ref FROM cigen_passes WHERE repository_id = {id} ORDER BY id")
        .select()
        .await?;
    rows.iter().map(|r| Ok((r.try_get("scope")?, r.try_get("key")?, r.try_get("sha")?, r.try_get("ref")?))).collect()
}

#[laravel::test(app = with_github)]
async fn a_push_to_the_default_branch_records_a_trusted_pass_a_pull_request_finds(
    app: Application,
) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, true).await?;
    let k = key("test", 1);
    record(&app, &push_main(r), &k).await.assert_status(201);
    // Recording the same key again changes nothing
    let again = record(&app, &push_main(r), &k).await;
    again.assert_status(200);
    assert_eq!(again.json()["recorded"], json!(true));
    // The token's commit and ref are recorded, never the body's
    assert_eq!(passes(r).await?, vec![("trusted".into(), k.clone(), SHA.into(), "refs/heads/main".into())]);
    let answer = lookup(&app, &pull_request(r, 7), &[k.clone(), key("lint", 2)]).await;
    answer.assert_ok();
    let passed = answer.json()["passed"].as_array().expect("passed").clone();
    assert_eq!(passed.len(), 1, "only keys that passed: {passed:?}");
    assert_eq!(
        (&passed[0]["key"], &passed[0]["scope"], &passed[0]["sha"], &passed[0]["ref"]),
        (&json!(k), &json!("trusted"), &json!(SHA), &json!("refs/heads/main"))
    );
    assert_eq!(passed[0]["run_url"], json!("https://github.com/acme/site/actions/runs/99"));
    assert_eq!(passed[0]["cigen_version"], json!("0.4.0"));
    assert!(passed[0]["recorded_at"].as_str().is_some_and(|t| t.ends_with('Z')));
    Ok(())
}

#[laravel::test(app = with_github)]
async fn pull_requests_read_their_own_and_main_s_passes_and_main_reads_none_of_theirs(
    app: Application,
) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, true).await?;
    let (pr_key, both) = (key("test", 3), key("build", 4));
    record(&app, &pull_request(r, 7), &pr_key).await.assert_status(201);
    record(&app, &pull_request(r, 7), &both).await.assert_status(201);
    record(&app, &push_main(r), &both).await.assert_status(201);
    let keys = [pr_key.clone(), both.clone()];
    // Its own scope first, then trusted
    assert_eq!(
        found(&app, &pull_request(r, 7), &keys).await,
        vec![(pr_key.clone(), "ref".into()), (both.clone(), "ref".into())]
    );
    assert_eq!(found(&app, &pull_request(r, 8), &keys).await, vec![(both.clone(), "trusted".into())]);
    assert_eq!(found(&app, &push_main(r), &keys).await, vec![(both.clone(), "trusted".into())]);
    // A push to another branch is a ref scope of its own
    assert_eq!(found(&app, &token(r, "push", "refs/heads/feature"), &[pr_key]).await, vec![]);
    // Another repository sees none of them
    let other = repo();
    let _other = installed(other, true).await?;
    assert_eq!(found(&app, &push_main(other), &keys).await, vec![]);
    Ok(())
}

#[laravel::test(app = with_github)]
async fn only_events_that_run_their_own_ref_s_code_may_record(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, true).await?;
    for event in ["pull_request_target", "workflow_run", "issue_comment"] {
        says(&record(&app, &token(r, event, "refs/heads/main"), &key("test", 5)).await, 403, "may not record");
    }
    for (n, (event, git_ref)) in [
        ("merge_group", "refs/heads/gh-readonly-queue/main/pr-1"),
        ("workflow_dispatch", "refs/heads/main"),
        ("schedule", "refs/heads/main"),
    ]
    .into_iter()
    .enumerate()
    {
        let n = u8::try_from(n).expect("small");
        record(&app, &token(r, event, git_ref), &key("test", 60 + n)).await.assert_status(201);
    }
    // A dispatch or schedule on main writes main's ref scope, not trusted
    let scopes: Vec<String> = passes(r).await?.into_iter().map(|p| p.0).collect();
    assert_eq!(scopes, ["refs/heads/gh-readonly-queue/main/pr-1", "refs/heads/main", "refs/heads/main"]);
    // But they may read trusted passes
    record(&app, &push_main(r), &key("test", 7)).await.assert_status(201);
    assert_eq!(found(&app, &token(r, "pull_request_target", "refs/heads/main"), &[key("test", 7)]).await.len(), 1);
    Ok(())
}

#[laravel::test(app = without_our_installation)]
async fn a_repository_whose_default_branch_isn_t_known_has_no_trusted_scope(app: Application) -> laravel::Result<()> {
    let r = repo();
    // No installation of the owner's, and none of ours: GitHub is never asked
    let _github = laravel::http::client::fake().with(JWKS_URL, jwks()).prevent_stray_requests();
    let k = key("test", 8);
    record(&app, &push_main(r), &k).await.assert_status(201);
    assert_eq!(passes(r).await?[0].0, "refs/heads/main");
    assert_eq!(found(&app, &pull_request(r, 7), std::slice::from_ref(&k)).await, vec![]);
    assert_eq!(found(&app, &push_main(r), std::slice::from_ref(&k)).await, vec![(k, "ref".into())]);
    Ok(())
}

#[laravel::test(app = with_github)]
async fn our_installation_reads_a_public_repository_whose_owner_hasn_t_installed_the_app(
    app: Application,
) -> laravel::Result<()> {
    let r = repo();
    let _github = github_through(r, 990, false);
    let k = key("test", 9);
    record(&app, &push_main(r), &k).await.assert_status(201);
    assert_eq!(found(&app, &pull_request(r, 7), std::slice::from_ref(&k)).await, vec![(k, "trusted".into())]);
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_repository_github_shows_under_another_owner_gets_no_trusted_scope(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = github_through(Repo { owner: r.owner + 1, ..r }, 990, false);
    record(&app, &push_main(r), &key("test", 10)).await.assert_status(201);
    assert_eq!(passes(r).await?[0].0, "refs/heads/main");
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_lookup_without_a_token_reads_a_public_repository_s_trusted_passes_only(
    app: Application,
) -> laravel::Result<()> {
    let public = repo();
    let _github = installed(public, false).await?;
    let (trusted, pr) = (key("test", 11), key("test", 12));
    record(&app, &push_main(public), &trusted).await.assert_status(201);
    record(&app, &pull_request(public, 7), &pr).await.assert_status(201);
    let anonymous = |id: i64| app.post("/cigen/v1/lookup").json(json!({ "keys": [trusted, pr], "repository_id": id }));
    let answer = anonymous(public.id).await;
    answer.assert_ok();
    assert_eq!(
        answer.json()["passed"].as_array().map(|p| p.iter().map(|p| p["key"].clone()).collect::<Vec<_>>()),
        Some(vec![json!(trusted)])
    );
    // A private repository's are never read without a token, and its answer is the same as for a repository with no
    // passes here (for which GitHub isn't asked: stray requests fail), so nobody learns which ones use the store
    let private = repo();
    let _private = installed(private, true).await?;
    record(&app, &push_main(private), &trusted).await.assert_status(201);
    let (hidden, unused) = (anonymous(private.id).await, anonymous(repo().id).await);
    for answer in [&hidden, &unused] {
        answer.assert_ok();
        assert_eq!(answer.text(), r#"{"passed":[]}"#);
    }
    says(&app.post("/cigen/v1/lookup").json(json!({ "keys": [trusted] })).await, 401, "repository_id");
    Ok(())
}

#[laravel::test(app = with_github)]
async fn only_github_actions_tokens_minted_for_cigen_are_taken(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, true).await?;
    let k = key("test", 13);
    let mut builds = claims(r, "push", "refs/heads/main");
    builds["aud"] = json!(DEFAULT_AUDIENCE);
    says(&record(&app, &signed(&builds, app_key()), &k).await, 401, "audience");
    says(&record(&app, &signed(&claims(r, "push", "refs/heads/main"), stranger_key()), &k).await, 401, "signature");
    says(&record(&app, "", &k).await, 401, "audience `cigen`");
    says(&lookup(&app, "not.a.token", std::slice::from_ref(&k)).await, 401, "");
    says(&app.post("/cigen/v1/record").json(json!({ "key": k, "job": "test" })).await, 401, "ID token");
    let mut not_a_ref = claims(r, "push", "main");
    not_a_ref["ref"] = json!("main");
    says(&record(&app, &signed(&not_a_ref, app_key()), &k).await, 403, "isn't a ref");
    // And a cigen token is no good for a build
    let answer = app
        .post("/api/v1/builds/oidc")
        .header("authorization", format!("Bearer {}", push_main(r)))
        .json(json!({ "build": { "commit": SHA, "branch": "main", "name": "default" } }))
        .await;
    says(&answer, 401, "audience");
    assert!(passes(r).await?.is_empty());
    Ok(())
}

#[laravel::test(app = with_github)]
async fn malformed_requests_are_refused(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, true).await?;
    let t = push_main(r);
    says(&lookup(&app, &t, &["cigen/1/0/test/ab".into()]).await, 400, "isn't a cigen key");
    says(&lookup(&app, &t, &vec![key("test", 14); 257]).await, 400, "at most 256");
    says(&record(&app, &t, &format!("cigen/01/0/test/{}", "a".repeat(64))).await, 400, "isn't a cigen key");
    says(
        &app.post("/cigen/v1/record").header("authorization", format!("Bearer {t}")).json(json!([1])).await,
        400,
        "JSON object",
    );
    let big = "x".repeat(70 * 1024);
    says(
        &app.post("/cigen/v1/lookup")
            .header("authorization", format!("Bearer {t}"))
            .json(json!({ "keys": [], "pad": big }))
            .await,
        400,
        "at most 64 KB",
    );
    lookup(&app, &t, &vec![key("test", 14); 256]).await.assert_ok();
    Ok(())
}

#[laravel::test(app = with_two_passes_each)]
async fn an_owner_over_its_passes_has_records_not_kept(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, true).await?;
    for n in 0..2 {
        record(&app, &push_main(r), &key("test", 20 + n)).await.assert_status(201);
    }
    let over = record(&app, &push_main(r), &key("test", 22)).await;
    over.assert_status(200);
    assert_eq!(over.json()["recorded"], json!(false));
    assert_eq!(passes(r).await?.len(), 2);
    // Expired passes don't count
    let id = r.id;
    db::query!("UPDATE cigen_passes SET last_hit_at = now() - interval '31 days' WHERE repository_id = {id}")
        .update()
        .await?;
    record(&app, &push_main(r), &key("test", 22)).await.assert_status(201);
    Ok(())
}

#[laravel::test(app = with_few_calls)]
async fn an_owner_over_its_rates_is_told_so_and_cigen_runs_the_jobs(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, true).await?;
    for n in 0..2 {
        record(&app, &push_main(r), &key("test", 30 + n)).await.assert_status(201);
    }
    let over = record(&app, &push_main(r), &key("test", 32)).await;
    over.assert_status(200);
    assert_eq!(over.json()["recorded"], json!(false));
    for _ in 0..2 {
        lookup(&app, &push_main(r), &[key("test", 30)]).await.assert_ok();
    }
    says(&lookup(&app, &push_main(r), &[key("test", 30)]).await, 429, "too many lookups");
    // Another owner's runs have counts of their own
    let other = repo();
    let _other = installed(other, true).await?;
    lookup(&app, &push_main(other), &[key("test", 30)]).await.assert_ok();
    Ok(())
}

#[laravel::test(app = with_few_tokenless_lookups)]
async fn lookups_without_a_token_never_spend_the_owner_s_counts(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, false).await?;
    let k = key("test", 50);
    record(&app, &push_main(r), &k).await.assert_status(201);
    let from = |host: u8| {
        app.post("/cigen/v1/lookup").with_ip([10, 9, 0, host]).json(json!({ "keys": [k], "repository_id": r.id }))
    };
    // Two a minute from one address
    from(1).await.assert_ok();
    from(1).await.assert_ok();
    says(&from(1).await, 429, "without a token");
    // Three a minute for the repository, from anyone
    from(2).await.assert_ok();
    says(&from(3).await, 429, "without a token");
    // The owner's runs still have all of theirs
    for _ in 0..2 {
        assert_eq!(found(&app, &pull_request(r, 7), std::slice::from_ref(&k)).await.len(), 1);
    }
    says(&lookup(&app, &pull_request(r, 7), std::slice::from_ref(&k)).await, 429, "too many lookups");
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_pass_expires_30_days_after_it_was_last_found(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, true).await?;
    let (found_lately, forgotten) = (key("test", 40), key("test", 41));
    record(&app, &push_main(r), &found_lately).await.assert_status(201);
    record(&app, &push_main(r), &forgotten).await.assert_status(201);
    let id = r.id;
    db::query!("UPDATE cigen_passes SET last_hit_at = now() - interval '29 days' WHERE repository_id = {id}")
        .update()
        .await?;
    // A hit starts its 30 days again
    assert_eq!(found(&app, &pull_request(r, 7), std::slice::from_ref(&found_lately)).await.len(), 1);
    db::query!("UPDATE cigen_passes SET last_hit_at = last_hit_at - interval '2 days' WHERE repository_id = {id}")
        .update()
        .await?;
    assert_eq!(found(&app, &pull_request(r, 7), &[found_lately.clone(), forgotten.clone()]).await.len(), 1);
    // An expired pass can be recorded again, as new
    record(&app, &push_main(r), &forgotten).await.assert_status(201);
    db::query!("UPDATE cigen_passes SET last_hit_at = now() - interval '31 days' WHERE repository_id = {id}")
        .update()
        .await?;
    assert!(app::domain::cigen_store::expire().await? >= 2);
    assert!(passes(r).await?.is_empty());
    Ok(())
}
