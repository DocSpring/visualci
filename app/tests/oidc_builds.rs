//! `POST /api/v1/builds/oidc` (sc-12401): a GitHub Actions run with `id-token: write` and no VisualCI token sends its
//! OIDC ID token and gets its build and a token for that build's uploads alone. GitHub (its JWKS and API) is faked,
//! and the ID tokens are signed here with a key made for the run.

use crate::github_key::{app_key, stranger_key};
use crate::upload_token_checks::{build, check_and_comment, only_its_own_build, only_reads_once_closed};
use app::forge::github_oidc::{DEFAULT_AUDIENCE, ISSUER};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client::HttpFake;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const MERGE: &str = "fedcba9876543210fedcba9876543210fedcba98";
const JWKS_URL: &str = "https://oidc.github.test/.well-known/jwks";
const KID: &str = "test-key";

fn configured(exchanges: &str) -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITHUB_APP_ID", "1"),
            ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key()),
            ("VISUALCI_GITHUB_OIDC_JWKS_URL", JWKS_URL),
            ("VISUALCI_GITHUB_OIDC_EXCHANGES_PER_REPOSITORY", exchanges),
            ("VISUALCI_GITHUB_OIDC_BUILDS_PER_RUN", "2"),
        ])
        .create()
}

fn with_github() -> Application {
    configured("100")
}

fn with_few_exchanges() -> Application {
    configured("3")
}

/// A PEM key's bytes, from the base64 the App setting takes.
fn pem(base64_pem: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(base64_pem).expect("base64")
}

/// GitHub's JWKS, publishing the test key as [`KID`].
fn jwks() -> Value {
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(&pem(app_key())).expect("the key");
    let jwk = jsonwebtoken::jwk::Jwk::from_encoding_key(&key, jsonwebtoken::Algorithm::RS256).expect("its JWK");
    let mut jwk = serde_json::to_value(jwk).expect("JSON");
    jwk["kid"] = json!(KID);
    jwk["use"] = json!("sig");
    json!({ "keys": [jwk] })
}

/// A push run's claims on acme/site (42, owned by 7), run 99, now.
fn push_claims() -> Value {
    let now = laravel::now().timestamp().as_second();
    json!({
        "iss": ISSUER, "aud": DEFAULT_AUDIENCE, "iat": now, "nbf": now - 5, "exp": now + 300,
        "jti": laravel::str::uuid7().to_string(), "sub": "repo:acme/site:ref:refs/heads/main",
        "repository": "acme/site", "repository_id": "42", "repository_owner": "acme", "repository_owner_id": "7",
        "run_id": "99", "run_number": "5", "run_attempt": "1", "event_name": "push", "ref": "refs/heads/main",
        "ref_type": "branch", "sha": HEAD, "actor": "someone", "workflow": "CI",
    })
}

/// A pull request run's claims: pull request #7 from `feature` into main, run on GitHub's merge commit.
fn pr_claims() -> Value {
    let mut c = push_claims();
    c["event_name"] = json!("pull_request");
    c["ref"] = json!("refs/pull/7/merge");
    c["sha"] = json!(MERGE);
    c["head_ref"] = json!("feature");
    c["base_ref"] = json!("main");
    c
}

/// An ID token for `claims`, signed with `key` (base64 PEM) as `alg`.
fn signed_with(claims: &Value, key: &str, alg: jsonwebtoken::Algorithm) -> String {
    let mut header = jsonwebtoken::Header::new(alg);
    header.kid = Some(KID.into());
    let key = match alg {
        jsonwebtoken::Algorithm::HS256 => jsonwebtoken::EncodingKey::from_secret(b"guessed"),
        _ => jsonwebtoken::EncodingKey::from_rsa_pem(&pem(key)).expect("the key"),
    };
    jsonwebtoken::encode(&header, claims, &key).expect("signed")
}

fn token(claims: &Value) -> String {
    signed_with(claims, app_key(), jsonwebtoken::Algorithm::RS256)
}

/// GitHub: the JWKS, acme/site as installation 70 sees it (`repository`), and its pull request #7 from the repository
/// itself (`head_repo` changes it), whose merge commit [`MERGE`] has [`HEAD`] as its second parent.
fn github_seeing(repository: impl Into<laravel::http::client::FakeHandler>, head_repo: u64) -> HttpFake {
    check_and_comment(
        laravel::http::client::fake()
            .with(JWKS_URL, jwks())
            .with("api.github.com/app/installations/70/access_tokens", json!({ "token": "t" }))
            .with("api.github.com/repositories/42", repository)
            .with(
                "api.github.com/repositories/42/pulls/7",
                json!({
                    "state": "open",
                    "head": { "sha": HEAD, "ref": "feature", "repo": { "id": head_repo, "full_name": "acme/site" } },
                    "base": { "ref": "main", "repo": { "id": 42, "full_name": "acme/site" } },
                }),
            )
            .with(
                &format!("api.github.com/repositories/42/commits/{MERGE}"),
                json!({ "sha": MERGE, "parents": [{ "sha": "1".repeat(40) }, { "sha": HEAD }] }),
            ),
    )
    .prevent_stray_requests()
}

/// acme/site (42), owned by account 7, as GitHub answers for it.
fn acme_site() -> Value {
    json!({ "id": 42, "full_name": "acme/site", "owner": { "id": 7, "login": "acme" } })
}

fn github_with(head_repo: u64) -> HttpFake {
    github_seeing(acme_site(), head_repo)
}

fn github() -> HttpFake {
    github_with(42)
}

/// acme/site's project, linked by GitHub's repository id 42 through installation 70 on account 7.
async fn project() -> laravel::Result<i64> {
    let org = fixtures::organization(&format!("acme-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "site").await?;
    let id = project.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/site', repository_id = '42', \
           forge_installation = '70' WHERE id = {id}"
    )
    .update()
    .await?;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type) \
         VALUES ('70', '7', 'acme', 'Organization') ON CONFLICT (installation_id) DO NOTHING"
    )
    .update()
    .await?;
    Ok(id)
}

/// What the CLI sends for a push run's build of [`HEAD`] on main.
fn push_build() -> Value {
    json!({ "build": { "commit": HEAD, "branch": "main", "name": "default", "environment_info": { "provider": "github" } } })
}

fn pr_build() -> Value {
    json!({ "build": { "commit": HEAD, "branch": "feature", "pr_number": 7, "base_branch": "main", "name": "default" } })
}

/// Exchange `id_token` with `body`: the answer.
async fn exchange(app: &Application, id_token: &str, body: Value) -> laravel::testing::TestResponse {
    app.post("/api/v1/builds/oidc").header("authorization", format!("Bearer {id_token}")).json(body).await
}

fn refused_with(answer: &laravel::testing::TestResponse, status: u16, says: &str) {
    answer.assert_status(status);
    assert!(answer.text().contains(says), "expected {says:?} in {}", answer.text());
}

#[laravel::test(app = with_github)]
async fn a_push_run_s_id_token_gets_its_build_and_a_token_for_it_alone(app: Application) -> laravel::Result<()> {
    let project_id = project().await?;
    let _github = github();
    let answer = exchange(&app, &token(&push_claims()), push_build()).await;
    answer.assert_ok();
    let json = answer.json().clone();
    let upload = json["upload_token"].as_str().expect("a token").to_string();
    assert!(upload.starts_with("vco_"), "{upload}");
    let pid = json["id"].as_str().unwrap().to_string();
    let row = build(&pid).await?;
    assert_eq!((row.commit_sha.as_str(), row.branch.as_str(), row.pr_number), (HEAD, "main", None));
    assert_eq!(row.nonce.as_deref(), Some("99-1-default"));
    assert!(!row.from_fork);
    assert_eq!(row.environment_info["auth"], "github_oidc");
    assert_eq!(row.created_by_user_id, None);

    // The token: this build's routes, and nothing else (no project or organization reads either)
    only_its_own_build(&app, project_id, &pid, &upload).await?;
    let auth = format!("Bearer {upload}");
    app.get("/api/v1/whoami").header("authorization", &auth).await.assert_status(401);
    // A fork token's prefix on it: each kind has its own key
    let as_fork = format!("Bearer vcf_{}", upload.trim_start_matches("vco_"));
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &as_fork).await.assert_status(401);
    // Once it isn't receiving, its token only reads it; and after six hours, not even that
    only_reads_once_closed(&app, &pid, &upload).await;
    let later = laravel::now().timestamp().as_second() + 6 * 3600 + 60;
    app.travel_to(laravel::time::Timestamp::from_second(later).unwrap());
    app.get(format!("/api/v1/builds/{pid}")).header("authorization", &auth).await.assert_status(401);
    Ok(())
}

/// On a thread with 4 MiB of stack: finalizing processes the build inside the request in tests (see fork_builds).
#[test]
fn an_oidc_build_is_uploaded_and_finalized_with_its_token() {
    const NAME: &str = "an_oidc_build_is_uploaded_and_finalized_with_its_token";
    std::thread::Builder::new()
        .name(format!("oidc_builds::{NAME}"))
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            laravel::testing::__run(async {
                let app = with_github();
                laravel::testing::__seed_test(&app, &format!("{}::{NAME}", module_path!()));
                app.scope(async || uploaded_and_finalized(app.clone()).await).await
            })
        })
        .expect("the test's thread starts")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        .expect("the test passes");
}

async fn uploaded_and_finalized(app: Application) -> laravel::Result<()> {
    project().await?;
    let _github = github();
    let answer = exchange(&app, &token(&pr_claims()), pr_build()).await;
    answer.assert_ok();
    let (pid, upload) = (
        answer.json()["id"].as_str().unwrap().to_string(),
        answer.json()["upload_token"].as_str().unwrap().to_string(),
    );
    let auth = format!("Bearer {upload}");
    app.post(format!("/api/v1/builds/{pid}/finalize"))
        .header("authorization", &auth)
        .json(json!({ "allow_empty": true }))
        .await
        .assert_ok();
    let made = build(&pid).await?;
    assert_ne!(made.state, "receiving");
    assert_eq!((made.branch.as_str(), made.pr_number, made.base_branch.as_deref()), ("feature", Some(7), Some("main")));
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_run_s_jobs_with_the_same_suite_join_one_build(app: Application) -> laravel::Result<()> {
    project().await?;
    let _github = github();
    // Each job asks GitHub for its own ID token (another jti), and finalize-only jobs join too
    let first = exchange(&app, &token(&push_claims()), push_build()).await;
    let second = exchange(&app, &token(&push_claims()), push_build()).await;
    first.assert_ok();
    second.assert_ok();
    assert_eq!(first.json()["id"], second.json()["id"]);
    assert_ne!(first.json()["upload_token"], Value::Null);
    // Another suite of the run is its own build; a re-run attempt starts again
    let mut named = push_build();
    named["build"]["name"] = json!("docs");
    let docs = exchange(&app, &token(&push_claims()), named).await;
    docs.assert_ok();
    assert_ne!(docs.json()["id"], first.json()["id"]);
    let mut attempt = push_claims();
    attempt["run_attempt"] = json!("2");
    let rerun = exchange(&app, &token(&attempt), push_build()).await;
    rerun.assert_ok();
    assert_ne!(rerun.json()["id"], first.json()["id"]);
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_replayed_id_token_makes_no_more_builds_than_the_run_may(app: Application) -> laravel::Result<()> {
    project().await?;
    let _github = github();
    let replayed = token(&push_claims());
    for name in ["one", "two"] {
        let mut body = push_build();
        body["build"]["name"] = json!(name);
        exchange(&app, &replayed, body).await.assert_ok();
    }
    let mut third = push_build();
    third["build"]["name"] = json!("three");
    refused_with(&exchange(&app, &replayed, third).await, 429, "has made 2 builds");
    // Joining a suite it already made is free
    let mut again = push_build();
    again["build"]["name"] = json!("one");
    exchange(&app, &replayed, again).await.assert_ok();
    // The build is the run's own: another commit, branch or a pull request is refused
    for (field, value) in [("commit", json!("1".repeat(40))), ("branch", json!("release")), ("pr_number", json!(3))] {
        let mut body = push_build();
        body["build"][field] = value;
        refused_with(&exchange(&app, &replayed, body).await, 403, "must be the run's own");
    }
    Ok(())
}

#[laravel::test(app = with_github)]
async fn tokens_that_aren_t_github_s_or_aren_t_for_visualci_are_refused(app: Application) -> laravel::Result<()> {
    project().await?;
    let _github = github();
    let claims = push_claims();
    let now = laravel::now().timestamp().as_second();
    refused_with(
        &exchange(&app, &signed_with(&claims, stranger_key(), jsonwebtoken::Algorithm::RS256), push_build()).await,
        401,
        "signature isn't GitHub's",
    );
    refused_with(
        &exchange(&app, &signed_with(&claims, "", jsonwebtoken::Algorithm::HS256), push_build()).await,
        401,
        "not RS256",
    );
    // alg none: an unsigned token
    let none = {
        use base64::Engine;
        let enc = |v: &Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
        format!("{}.{}.", enc(&json!({ "alg": "none", "kid": KID })), enc(&claims))
    };
    refused_with(&exchange(&app, &none, push_build()).await, 401, "not RS256");
    let cases: [(&str, Value, &str); 4] = [
        ("iss", json!("https://token.actions.githubusercontent.com.evil"), "issuer"),
        ("aud", json!("https://other.example"), "audience"),
        ("exp", json!(now - 600), "expired"),
        ("nbf", json!(now + 600), "isn't valid yet"),
    ];
    for (claim, value, says) in cases {
        let mut c = claims.clone();
        c[claim] = value;
        refused_with(&exchange(&app, &token(&c), push_build()).await, 401, says);
    }
    let mut old = claims.clone();
    old["iat"] = json!(now - 3600);
    old["exp"] = json!(now + 3600);
    refused_with(&exchange(&app, &token(&old), push_build()).await, 401, "too old");
    // No ID token at all: says what the job needs
    let bare = app.post("/api/v1/builds/oidc").json(push_build()).await;
    refused_with(&bare, 401, "id-token: write");
    let none: i64 = db::query!("SELECT count(*) FROM builds").scalar().await?.unwrap();
    assert_eq!(none, 0);
    Ok(())
}

#[laravel::test(app = with_github)]
async fn only_the_linked_repository_by_its_id_gets_a_build(app: Application) -> laravel::Result<()> {
    let project_id = project().await?;
    let _github = github();
    // Same name, another repository (deleted and made again, say): its id doesn't match
    let mut renamed = push_claims();
    renamed["repository_id"] = json!("43");
    refused_with(&exchange(&app, &token(&renamed), push_build()).await, 403, "no VisualCI project is linked");
    // The right id, another owner than the installation's account
    let mut owner = push_claims();
    owner["repository_owner_id"] = json!("8");
    refused_with(&exchange(&app, &token(&owner), push_build()).await, 403, "owner");
    // The App uninstalled
    db::query!("UPDATE projects SET forge_installation = NULL WHERE id = {project_id}").update().await?;
    refused_with(&exchange(&app, &token(&push_claims()), push_build()).await, 403, "App isn't installed");
    // Unlinked
    db::query!("UPDATE projects SET repository_id = NULL WHERE id = {project_id}").update().await?;
    refused_with(&exchange(&app, &token(&push_claims()), push_build()).await, 403, "no VisualCI project is linked");
    Ok(())
}

/// VisualCI may not know the installation's account (no row, as a link made from the project's page leaves it), and a
/// repository transferred to another owner keeps its id: GitHub is asked each time, and must agree.
#[laravel::test(app = with_github)]
async fn github_confirms_the_repository_s_owner_through_the_installation(app: Application) -> laravel::Result<()> {
    project().await?;
    db::query!("DELETE FROM github_installations WHERE installation_id = '70'").update().await?;
    let seen = "oidc-github:70:/repositories/42";
    {
        let _github = github();
        exchange(&app, &token(&push_claims()), push_build()).await.assert_ok();
    }
    // Transferred: GitHub names another owner than the token's
    laravel::cache::forget(seen).await?;
    {
        let mut moved = acme_site();
        moved["owner"]["id"] = json!(8);
        let _github = github_seeing(moved, 42);
        refused_with(&exchange(&app, &token(&push_claims()), push_build()).await, 403, "owner");
    }
    // The installation can't see the repository (removed from it, or another account's)
    laravel::cache::forget(seen).await?;
    {
        let missing = laravel::http::client::response().status(404).json(json!({ "message": "Not Found" }));
        let _github = github_seeing(missing, 42);
        refused_with(&exchange(&app, &token(&push_claims()), push_build()).await, 403, "can't see acme/site");
    }
    Ok(())
}

#[laravel::test(app = with_github)]
async fn runs_people_outside_the_repository_can_start_are_refused(app: Application) -> laravel::Result<()> {
    project().await?;
    let _github = github();
    // A comment, an issue or a star starts a run on the default branch, with id-token: write, for anyone
    for event in ["issue_comment", "issues", "discussion", "discussion_comment", "watch", "fork", "release"] {
        let mut c = push_claims();
        c["event_name"] = json!(event);
        refused_with(&exchange(&app, &token(&c), push_build()).await, 403, "only push, pull_request");
    }
    Ok(())
}

#[laravel::test(app = with_github)]
async fn manual_scheduled_and_merge_queue_runs_get_their_build(app: Application) -> laravel::Result<()> {
    project().await?;
    let _github = github();
    // Each its own run: a run attempt makes at most two builds here
    for (event, name, run) in [("workflow_dispatch", "dispatched", "100"), ("schedule", "nightly", "101")] {
        let mut c = push_claims();
        c["event_name"] = json!(event);
        c["run_id"] = json!(run);
        let mut body = push_build();
        body["build"]["name"] = json!(name);
        let answer = exchange(&app, &token(&c), body).await;
        answer.assert_ok();
        let made = build(answer.json()["id"].as_str().unwrap()).await?;
        assert_eq!((made.branch.as_str(), made.commit_sha.as_str()), ("main", HEAD), "{event}");
    }
    // A merge queue's run: the queue's branch and the commit GitHub made for it
    let queue = format!("gh-readonly-queue/main/pr-7-{}", "3".repeat(40));
    let mut c = push_claims();
    c["event_name"] = json!("merge_group");
    c["run_id"] = json!("102");
    c["ref"] = json!(format!("refs/heads/{queue}"));
    let mut body = push_build();
    body["build"]["branch"] = json!(queue);
    body["build"]["name"] = json!("queued");
    let answer = exchange(&app, &token(&c), body.clone()).await;
    answer.assert_ok();
    let made = build(answer.json()["id"].as_str().unwrap()).await?;
    assert_eq!((made.branch.as_str(), made.pr_number), (queue.as_str(), None));
    // Its build must be the queue branch's, and only a merge_group run's may be
    let mut on_main = push_build();
    on_main["build"]["name"] = json!("queued-main");
    refused_with(&exchange(&app, &token(&c), on_main).await, 403, "branch");
    let mut main_run = c.clone();
    main_run["ref"] = json!("refs/heads/main");
    refused_with(&exchange(&app, &token(&main_run), push_build()).await, 403, "merge queue's branch");
    let mut pushed = c;
    pushed["event_name"] = json!("push");
    body["build"]["name"] = json!("pushed");
    refused_with(&exchange(&app, &token(&pushed), body).await, 403, "can't be for the merge queue's branch");
    Ok(())
}

/// The body is checked before the token is counted or GitHub asked anything.
#[laravel::test(app = with_few_exchanges)]
async fn a_bad_body_is_refused_before_the_token_counts(app: Application) -> laravel::Result<()> {
    project().await?;
    let nothing = laravel::http::client::fake().prevent_stray_requests();
    for _ in 0..4 {
        let mut body = push_build();
        body["build"]["name"] = json!("x".repeat(101));
        refused_with(&exchange(&app, &token(&push_claims()), body).await, 400, "name must be 1 to 100 characters");
        let mut body = push_build();
        body["build"]["environment"] = json!("Not An Environment");
        refused_with(&exchange(&app, &token(&push_claims()), body).await, 400, "environment must be");
    }
    drop(nothing);
    let _github = github();
    exchange(&app, &token(&push_claims()), push_build()).await.assert_ok();
    Ok(())
}

#[laravel::test(app = with_github)]
async fn runs_a_fork_can_start_are_refused(app: Application) -> laravel::Result<()> {
    project().await?;
    for event in ["pull_request_target", "workflow_run"] {
        let _github = github();
        let mut c = push_claims();
        c["event_name"] = json!(event);
        refused_with(&exchange(&app, &token(&c), push_build()).await, 403, "project token");
    }
    // A pull request build must be the run's: its number, branch, and the head its merge commit was made from
    let github_answers = github();
    let mut other_head = pr_build();
    other_head["build"]["commit"] = json!("2".repeat(40));
    refused_with(&exchange(&app, &token(&pr_claims()), other_head).await, 403, "isn't the head commit");
    let mut as_main = pr_build();
    as_main["build"]["branch"] = json!("main");
    refused_with(&exchange(&app, &token(&pr_claims()), as_main).await, 403, "pull request #7's");
    // A tag's run isn't a branch's
    let mut tag = push_claims();
    tag["ref"] = json!("refs/tags/v1");
    refused_with(&exchange(&app, &token(&tag), push_build()).await, 403, "not a branch");
    // A fork's pull request (a private repository may give its runs ID tokens). Last: GitHub's answer about the pull
    // request is remembered for 30 seconds
    drop(github_answers);
    laravel::cache::forget("oidc-github:70:/repositories/42/pulls/7").await?;
    let _github = github_with(777);
    refused_with(&exchange(&app, &token(&pr_claims()), pr_build()).await, 403, "comes from a fork");
    Ok(())
}

#[laravel::test(app = with_few_exchanges)]
async fn exchanges_are_limited_per_repository(app: Application) -> laravel::Result<()> {
    project().await?;
    let _github = github();
    for _ in 0..3 {
        exchange(&app, &token(&push_claims()), push_build()).await.assert_ok();
    }
    refused_with(&exchange(&app, &token(&push_claims()), push_build()).await, 429, "too many ID tokens");
    Ok(())
}
