//! cigen's black-box conformance harness against cigen's pass-record store (sc-12886): the harness
//! (`cigen-store-conformance`, built by `scripts/ci/cigen_conformance.sh` at a pinned commit of DocSpring/cigen and
//! named by `CIGEN_CONFORMANCE_BIN`) runs every protocol case cigen's reference store passes, through HTTP alone.
//!
//! A loopback port stands in for the API host. It passes `/cigen/v1/*` to the app and answers the harness's two
//! commands, which reach it with curl:
//!
//! - `/_token`: the claims the harness asks for, as a GitHub Actions ID token signed with the test key the faked JWKS
//!   publishes (`cigen_support`).
//! - `/_setup`: a repository GitHub knows (its owner, default branch and visibility, answered through the owner's
//!   installation of the App) and the trusted refs its owner lists on the account page.
//!
//! What the harness doesn't cover, promotion on merge and the quotas, `cigen_promotion` and `cigen_store` do.
//!
//! CI must set `CIGEN_CONFORMANCE_BIN`. Elsewhere, without it, the test says so and passes.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use crate::cigen_support::{JWKS_URL, child_output, claims, pass_to_app, receive, reply, signed, with_github};
use crate::github_key::{app_key, jwks};
use app::domain::cigen_account;
use laravel::db;
use laravel::http::client::Request;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// The harness, or `None` outside CI when `CIGEN_CONFORMANCE_BIN` isn't set.
fn harness() -> Option<String> {
    match std::env::var("CIGEN_CONFORMANCE_BIN") {
        Ok(bin) if !bin.is_empty() => Some(bin),
        _ => {
            assert!(
                std::env::var_os("CI").is_none(),
                "CI runs cigen's conformance harness: set CIGEN_CONFORMANCE_BIN (scripts/ci/cigen_conformance.sh)"
            );
            eprintln!("cigen's conformance harness wasn't run: set CIGEN_CONFORMANCE_BIN");
            None
        }
    }
}

/// The repositories GitHub knows, by id: what `GET /repositories/{id}` answers.
type Repositories = Arc<Mutex<HashMap<i64, Value>>>;

#[laravel::test(app = with_github)]
async fn cigen_s_conformance_harness_passes(app: Application) -> laravel::Result<()> {
    let Some(bin) = harness() else { return Ok(()) };
    let repositories: Repositories = Arc::default();
    let known = repositories.clone();
    let _github = laravel::http::client::fake()
        .with(JWKS_URL, jwks())
        .with("api.github.com/app/installations/*/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/*", move |request: &Request| {
            let id = request.url().rsplit('/').next().and_then(|id| id.parse::<i64>().ok());
            match id.and_then(|id| known.lock().unwrap().get(&id).cloned()) {
                Some(repository) => laravel::http::client::response().json(repository),
                None => laravel::http::client::response().status(404).json(json!({ "message": "Not Found" })),
            }
        })
        .prevent_stray_requests();
    let lister = app::testing::fixtures::person("Owner").await?;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let command = |path: &str| format!("curl -fsS --data-binary @- {base}/{path}");
    let mut child = tokio::process::Command::new(&bin)
        .env("CIGEN_CONFORMANCE_URL", format!("{base}/cigen"))
        .env("CIGEN_CONFORMANCE_TOKEN_CMD", command("_token"))
        .env("CIGEN_CONFORMANCE_SETUP_CMD", command("_setup"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("the harness runs");
    let (said, errors) = child_output(&mut child);
    let status = tokio::time::timeout(std::time::Duration::from_secs(300), async {
        loop {
            tokio::select! {
                status = child.wait() => break status.unwrap(),
                accepted = listener.accept() => {
                    answer(&app, accepted.unwrap().0, &repositories, lister.id).await;
                }
            }
        }
    })
    .await
    .expect("the harness finishes within five minutes");
    let (said, errors) = (said.await.unwrap(), errors.await.unwrap());
    println!("{said}");
    let failed: Vec<&str> = said.lines().filter(|l| l.starts_with("FAIL")).collect();
    assert!(failed.is_empty() && status.success(), "cigen's conformance harness failed:\n{said}\n{errors}");
    assert!(said.contains("cases passed"), "the harness ran no cases:\n{said}\n{errors}");
    Ok(())
}

/// Answer one HTTP/1.1 request on `stream`: a token, a repository's setup, or a store request passed to the app.
async fn answer(app: &Application, mut stream: tokio::net::TcpStream, repositories: &Repositories, lister: i64) {
    let Some(request) = receive(&mut stream).await else { return };
    let (status, text) = match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/_token") => (200, token(&request.body)),
        ("POST", "/_setup") => match setup(&request.body, repositories, lister).await {
            Ok(()) => (200, "{}".to_string()),
            Err(e) => (500, e.to_string()),
        },
        ("POST", p) if p.starts_with("/cigen/v1/") => pass_to_app(app, request).await,
        _ => (404, "{}".to_string()),
    };
    reply(stream, status, &text).await;
}

/// The value at `name` in the harness's claims, as GitHub writes it: a string.
fn text(input: &Value, name: &str) -> String {
    match &input[name] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A commit for the harness's `sha`: GitHub's are 40 hex characters, and the store refuses any other (as builds do),
/// while the harness at this pin sends names (`sha-of-push-refs-heads-main`). Each name maps to one commit. cigen is
/// changing the harness to send commits; this goes when the pin moves past that.
fn commit(sha: &str) -> String {
    if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return sha.to_string();
    }
    let mut out: String = sha.bytes().map(|b| format!("{b:02x}")).collect();
    out.truncate(40);
    format!("{out:0<40}")
}

/// A GitHub Actions ID token for the claims the harness sent, signed with the key the faked JWKS publishes.
fn token(body: &[u8]) -> String {
    let input: Value = serde_json::from_slice(body).expect("the harness sends JSON claims");
    let mut all = claims(crate::cigen_support::repo(), "push", "refs/heads/main");
    for name in ["repository_id", "repository_owner_id", "ref", "event_name", "sha", "run_id", "run_attempt", "aud"] {
        all[name] = Value::String(text(&input, name));
    }
    all["sha"] = Value::String(commit(&text(&input, "sha")));
    all["sub"] = Value::String(format!("repo:acme/site:ref:{}", text(&input, "ref")));
    signed(&all, app_key())
}

/// Make GitHub know the repository the harness describes, through its owner's installation of the App, and list its
/// trusted refs as its owner would on the account page.
async fn setup(body: &[u8], repositories: &Repositories, lister: i64) -> laravel::Result<()> {
    let input: Value = serde_json::from_slice(body)?;
    let id = input["repository_id"].as_i64().ok_or_else(|| laravel::Error::msg("no repository_id"))?;
    let owner = input["owner_id"].as_i64().unwrap_or(id);
    let public = input["public"].as_bool().unwrap_or(false);
    repositories.lock().unwrap().insert(
        id,
        json!({
            "id": id, "full_name": "acme/site", "owner": { "id": owner, "login": "acme" },
            "default_branch": input["default_branch"], "private": !public,
            "visibility": if public { "public" } else { "private" },
        }),
    );
    let account = owner.to_string();
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type) \
         SELECT {account}, {account}, 'acme', 'Organization' \
         WHERE NOT EXISTS (SELECT 1 FROM github_installations WHERE account_id = {account})"
    )
    .update()
    .await?;
    let patterns: Vec<String> = input["trusted_refs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|r| r.strip_prefix("refs/heads/").unwrap_or(r).to_string())
        .collect();
    cigen_account::set_trusted(owner, id, &patterns, lister).await?;
    // The store remembers GitHub's answer for an hour: a repository the harness changes is asked again
    laravel::cache::forget(&format!("cigen-repository:{id}")).await?;
    Ok(())
}
