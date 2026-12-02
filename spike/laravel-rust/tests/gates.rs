//! The spike's two gates, end to end against Postgres (`DATABASE_URL`, an empty database):
//! 1. An MCP client connects with OAuth (oauth-provider-laravel) and uses rmcp's Streamable HTTP service mounted under
//!    a Laravel route: `initialize`, `tools/list`, and a tool that reads the database.
//! 2. The storage slice: migrations with the `effective_snapshots` view, models over it, and `get_build` returning a
//!    build's own snapshots and the ones its sourced group reads from an earlier build.
//! Plus a compare job on the database queue, and a build's status over server-sent events.

use app::models::{Build, Membership, Organization, Project, Snapshot, User};
use base64::Engine;
use laravel::Application;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const REDIRECT: &str = "http://127.0.0.1:33418/callback";
const VERIFIER: &str = "a-pkce-code-verifier-that-is-long-enough-to-be-valid-0123456789";

async fn app() -> Application {
    let url = std::env::var("DATABASE_URL").expect("DATABASE_URL: an empty Postgres database for the spike");
    let app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_URL", "http://localhost"),
            ("APP_NAME", "VisualCI"),
            ("APP_ENV", "testing"),
            ("BCRYPT_ROUNDS", "4"),
            ("CACHE_STORE", "memory"),
            ("SESSION_DRIVER", "memory"),
            ("QUEUE_CONNECTION", "database"),
            ("DB_CONNECTION", "pgsql"),
            ("DATABASE_URL", url.as_str()),
            ("OAUTH_TOKEN_PREFIX", "vci_"),
        ])
        .create();
    app.boot().await.expect("the application boots");
    app.command("migrate:fresh --force").await.assert_successful();
    app
}

fn rpc(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

/// What the spike seeds: Ada in org `acme`, project `docs`, build #1 holding group `a` (2 snapshots) and group `b`
/// (1), and build #2 holding its own changed group `b` and reading group `a` from #1.
async fn seed(app: &Application) -> User {
    app.scope(async || -> laravel::Result<User> {
        let ada = create!(User { name: "Ada Lovelace", email: "ada@example.com", password: "password" }).await?;
        let org = create!(Organization { pid: laravel::str::uuid7(), slug: "acme", name: "Acme" }).await?;
        create!(Membership { organization_id: org.id, user_id: ada.id }).await?;
        let project = create!(Project { pid: laravel::str::uuid7(), organization_id: org.id, slug: "docs", name: "Docs" }).await?;
        let parents: Vec<String> = (0..100).map(|i| format!("{i:040x}")).collect();
        let first = create!(Build {
            pid: laravel::str::uuid7(), project_id: project.id, number: 1, commit_sha: "c1", branch: "main",
            pr_number: None, conclusion: None, base_build_id: None, group_depth: None, completed_at: None,
            parent_commits: db::Json(parents.clone()),
        })
        .await?;
        let snap = |build_id: i64, group: &'static str, name: &'static str, state: &'static str| async move {
            create!(Snapshot {
                pid: laravel::str::uuid7(), build_id, group_key: group, name, kind: "image",
                source_fingerprint: format!("fp-{name}"), source_blob: None, base_snapshot_id: None, review: None,
                state,
            })
            .await
        };
        snap(first.id, "a", "a/x/1.png", "added").await?;
        snap(first.id, "a", "a/x/2.png", "added").await?;
        snap(first.id, "b", "b/x/1.png", "added").await?;
        let second = create!(Build {
            pid: laravel::str::uuid7(), project_id: project.id, number: 2, commit_sha: "c2", branch: "main",
            pr_number: None, conclusion: None, base_build_id: Some(first.id), group_depth: None, completed_at: None,
            parent_commits: db::Json(vec!["c1".to_string()]),
        })
        .await?;
        snap(second.id, "b", "b/x/1.png", "changed").await?;
        let (id, holder) = (second.id, first.id);
        db::query!(
            "INSERT INTO build_groups (build_id, key, hash, snapshot_count, source_build_id) \
             VALUES ({id}, 'a', 'h', 2, {holder}), ({id}, 'b', 'h2', 1, NULL)"
        )
        .insert()
        .await?;
        // The ancestry lookup: a Vec doesn't bind as a Postgres array (no `= ANY($1)`), so it's spread, one
        // parameter per SHA (at most 201).
        let commits = vec!["c1".to_string(), "zz".to_string()];
        let found = db::query!("SELECT COUNT(*) FROM builds WHERE commit_sha IN ({...commits})").scalar::<i64>().await?;
        assert_eq!(found, Some(1));
        Ok(ada)
    })
    .await
    .expect("seeded")
}

async fn token(app: &Application) -> String {
    let registered = app
        .post("/oauth/register")
        .json(json!({ "client_name": "Claude", "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "none" }))
        .await;
    registered.assert_status(201);
    let client_id = registered.json()["client_id"].as_str().unwrap().to_string();
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
    let params = [
        ("response_type", "code"),
        ("client_id", client_id.as_str()),
        ("redirect_uri", REDIRECT),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", "xyz"),
        ("resource", "http://localhost/mcp"),
        ("scope", "mcp"),
    ];
    let query = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(params).finish();
    let guest = app.get(&format!("/oauth/authorize?{query}")).await;
    let signed_in = app
        .post("/login")
        .with_cookies_from(&guest)
        .form([("email", "ada@example.com"), ("password", "password")])
        .await;
    signed_in.assert_redirect();
    let mut form: Vec<(&str, &str)> = params.to_vec();
    form.push(("decision", "approve"));
    let approved = app.post("/oauth/authorize").with_cookies_from(&signed_in).form(form).await;
    approved.assert_status(303);
    let location = url::Url::parse(approved.header("location").unwrap()).unwrap();
    let code = location.query_pairs().find(|(k, _)| k == "code").expect("a code").1.to_string();
    let tokens = app
        .post("/oauth/token")
        .form([
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", REDIRECT),
            ("client_id", client_id.as_str()),
            ("code_verifier", VERIFIER),
            ("resource", "http://localhost/mcp"),
        ])
        .await;
    tokens.assert_ok();
    tokens.json()["access_token"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn gates() {
    let app = app().await;
    seed(&app).await;

    // Gate 1: no token gets the OAuth challenge; with one, rmcp answers.
    app.post("/mcp")
        .json(rpc(1, "initialize", json!({ "protocolVersion": "2025-06-18" })))
        .await
        .assert_status(401)
        .assert_header_contains("www-authenticate", "/.well-known/oauth-protected-resource/mcp");
    let access = token(&app).await;
    let accept = "application/json, text/event-stream";
    let init = app
        .post("/mcp")
        .token(&access)
        .json(rpc(1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "spike", "version": "0" } })))
        .header("accept", accept)
        .await;
    init.assert_ok();
    println!("initialize: {}", init.json());
    let tools = app.post("/mcp").token(&access).json(rpc(2, "tools/list", json!({}))).header("accept", accept).await;
    tools.assert_ok();
    let names: Vec<String> =
        tools.json()["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().into()).collect();
    assert_eq!(names, vec!["get_build", "whoami"]);
    let who = app
        .post("/mcp")
        .token(&access)
        .json(rpc(3, "tools/call", json!({ "name": "whoami", "arguments": {} })))
        .header("accept", accept)
        .await;
    assert_eq!(who.json()["result"]["structuredContent"]["email"], "ada@example.com");

    // Gate 2: get_build reads build #2 through the view: its own changed b/x/1.png, and group `a` from #1.
    let got = app
        .post("/mcp")
        .token(&access)
        .json(rpc(4, "tools/call", json!({ "name": "get_build", "arguments": { "project": "acme/docs", "number": 2 } })))
        .header("accept", accept)
        .await;
    got.assert_ok();
    let build = got.json()["result"]["structuredContent"].clone();
    println!("get_build: {build}");
    assert_eq!(build["groups"], json!({ "total": 2, "read_from_earlier_builds": 1 }));
    let snaps: Vec<(String, String, bool)> = build["snapshots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["name"].as_str().unwrap().into(), s["state"].as_str().unwrap().into(), s["sourced"].as_bool().unwrap()))
        .collect();
    assert_eq!(
        snaps,
        vec![
            ("a/x/1.png".into(), "unchanged".into(), true),
            ("a/x/2.png".into(), "unchanged".into(), true),
            ("b/x/1.png".into(), "changed".into(), false),
        ]
    );
    let other = app
        .post("/mcp")
        .token(&access)
        .json(rpc(5, "tools/call", json!({ "name": "get_build", "arguments": { "project": "other/docs", "number": 2 } })))
        .header("accept", accept)
        .await;
    assert_eq!(other.json()["result"]["isError"], true);

    // A compare job on the database queue, run by a worker.
    let snapshot_id = app
        .scope(async || db::query!("SELECT id FROM snapshots WHERE name = 'b/x/1.png' AND state = 'changed'").scalar::<i64>().await)
        .await
        .unwrap()
        .unwrap();
    app.post(&format!("/api/v1/snapshots/{snapshot_id}/compare"))
        .token(&access)
        .json(json!({ "base": "{\"a\": 1}", "head": "{\"a\": 2}" }))
        .await
        .assert_ok();
    app.command("queue:work --stop-when-empty").await.assert_successful();
    let (pages, texts) = app
        .scope(async || {
            let pages = db::query!("SELECT COUNT(*) FROM snapshot_pages").scalar::<i64>().await.unwrap();
            let texts = db::query!("SELECT COUNT(*) FROM texts").scalar::<i64>().await.unwrap();
            (pages, texts)
        })
        .await;
    assert_eq!((pages, texts), (Some(1), Some(2)), "one changed page row, both texts stored once");

    // Server-sent events: build #1's status, until it completes.
    let first = app.scope(async || Build::query().filter(Build::number.eq(1)).first().await).await.unwrap().unwrap();
    let id = first.id;
    app.scope(async || db::query!("UPDATE builds SET state = 'completed' WHERE id = {id}").update().await).await.unwrap();
    let events = app.get(&format!("/api/v1/builds/{id}/events")).token(&access).await;
    events.assert_ok();
    println!("events: {}", events.text());
    assert!(events.text().contains("\"state\":\"completed\""));
}
