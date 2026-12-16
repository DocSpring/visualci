//! The public MCP server's tools: today's answers (tests/golden/mcp) for the same calls. `whoami`'s `via` and
//! `list_builds`' compact lines are deliberate changes from today's answers.

use crate::golden;

use std::collections::HashMap;
use std::sync::Mutex;

use app::models::{Feedback, Organization, User};
use base64::Engine;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

mod check_config;
mod credits;
mod first_build;
mod guesses;
mod organizations;
mod review_notes;
mod settings;
mod whoami;

struct Fixture {
    org: String,
    organization_id: i64,
    project_id: i64,
    user_token: String,
    project_token: String,
}

async fn token(table: &str, owner: i64, name: &str, prefix: &str) -> laravel::Result<String> {
    let token = format!("{prefix}_{}", laravel::str::uuid7().simple());
    let hash = app::models::token_hash(&token);
    let short = &token[..6];
    if table == "user_tokens" {
        db::query!(
            "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
             VALUES ({owner}, {name}, {hash}, {short}, now(), now())"
        )
        .insert()
        .await?;
    } else {
        db::query!(
            "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
             VALUES ({owner}, {name}, {hash}, {short}, now(), now())"
        )
        .insert()
        .await?;
    }
    Ok(token)
}

/// Today's fixture: an owner (admin) of `org-xxxxxxxx` with projects `pdfs` and `shots`, a personal token and a
/// project token for `pdfs`.
async fn fixture() -> laravel::Result<Fixture> {
    // A hyphenated UUID, as today's fixture had: the golden files' normalizer replaces it.
    let email = format!("{}@example.com", laravel::str::uuid7());
    let user = create!(User { pid: laravel::str::uuid7(), name: "owner", email: email, staff: false }).await?;
    let slug = format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..]);
    let org = create!(Organization { pid: laravel::str::uuid7(), slug: slug.clone(), name: "Org" }).await?;
    app::testing::fixtures::member(&org, &user, "admin").await?;
    let project = create!(app::models::Project {
        pid: laravel::str::uuid7(),
        organization_id: org.id,
        slug: "pdfs",
        name: "PDFs"
    })
    .await?;
    create!(app::models::Project {
        pid: laravel::str::uuid7(),
        organization_id: org.id,
        slug: "shots",
        name: "Screenshots"
    })
    .await?;
    // Token ids show in the answers. The test databases are reused with their rows rolled back, but sequences don't roll
    // back, so they start again here: the project token is 1, and the next one 3, as with today's fixture (a fresh
    // database, with a second project's token as 2).
    // These tests' CI token reviews (a project's own default is off: `a_project_can_keep_approving_with_people`).
    let org_id = org.id;
    db::query!("UPDATE projects SET tokens_can_approve = true WHERE organization_id = {org_id}").update().await?;
    db::query!("ALTER SEQUENCE project_tokens_id_seq RESTART WITH 1").statement().await?;
    db::query!("ALTER SEQUENCE user_tokens_id_seq RESTART WITH 1").statement().await?;
    let user_token = token("user_tokens", user.id, "agent", "vcu").await?;
    let project_token = token("project_tokens", project.id, "ci", "vci").await?;
    db::query!("SELECT setval('project_tokens_id_seq', 2)").statement().await?;
    Ok(Fixture { org: slug, organization_id: org.id, project_id: project.id, user_token, project_token })
}

/// How many times each test has called each tool, for the golden files' names (`get_build-2.json`).
static CALLS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

/// Call a tool, check the answer against today's (`tests/golden/mcp/<test>/<tool>[-n].json`), and return (is_error,
/// structured content or the first text block).
async fn call(app: &Application, test: &str, token: &str, tool: &str, args: Value) -> (bool, Value) {
    let n = {
        let mut calls = CALLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = calls.get_or_insert_with(HashMap::new).entry(format!("{test}/{tool}")).or_insert(0);
        *n += 1;
        *n
    };
    let name = if n == 1 { tool.to_string() } else { format!("{tool}-{n}") };
    call_named(app, test, &name, token, tool, args).await
}

/// [`call`], with the golden file named for the case it checks (`check_config/unknown-field.json`) rather than counted.
async fn call_named(app: &Application, test: &str, name: &str, token: &str, tool: &str, args: Value) -> (bool, Value) {
    let response = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        // After the body: `json` sets `accept: application/json`, and MCP's Streamable HTTP wants both.
        .json(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }),
        )
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let body = response.json().clone();
    let result = body["result"].clone();
    assert!(result.is_object(), "{tool}: {body}");
    golden::check("mcp", test, name, &json!({ "arguments": args, "result": result }));
    let is_error = result["isError"].as_bool().unwrap_or(false);
    let value = if result["structuredContent"].is_null() {
        json!(result["content"][0]["text"])
    } else {
        result["structuredContent"].clone()
    };
    (is_error, value)
}

/// A file the blob store already has, so registering it asks for no upload, and processing can read it.
async fn stored(text: &str) -> laravel::Result<()> {
    let store = app::testing::fixtures::blob_store().await?;
    app::domain::blobs::put(&store, text.as_bytes().to_vec(), "text/plain").await?;
    Ok(())
}

#[laravel::test]
async fn rejects_requests_without_a_valid_token(app: Application) -> laravel::Result<()> {
    app.post("/mcp")
        .header("authorization", "Bearer vcu_wrong")
        .header("accept", "application/json, text/event-stream")
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .await
        .assert_status(401)
        .assert_header_contains("www-authenticate", "error=\"invalid_token\"");
    Ok(())
}

/// The auth-params of a `Bearer` challenge (RFC 6750 section 3, RFC 9110 section 11.6.1): `key="value"` pairs after
/// the scheme, separated by commas, as an MCP client reads them.
fn bearer_params(header: &str) -> std::collections::HashMap<String, String> {
    let rest = header.strip_prefix("Bearer ").unwrap_or_else(|| panic!("not a Bearer challenge: {header}"));
    let mut params = std::collections::HashMap::new();
    let mut rest = rest.trim();
    while let Some((key, after)) = rest.split_once('=') {
        let after = after.trim_start();
        let (value, tail) = match after.strip_prefix('"') {
            Some(quoted) => {
                let end = quoted.find('"').unwrap_or_else(|| panic!("unterminated value in {header}"));
                (&quoted[..end], &quoted[end + 1..])
            }
            None => after.split_once(',').map_or((after, ""), |(v, t)| (v, t)),
        };
        params.insert(key.trim().to_string(), value.to_string());
        rest = tail.trim_start().trim_start_matches(',').trim_start();
    }
    params
}

/// An MCP client's connect flow, as Claude Code follows it (the MCP spec's authorization section, 2025-06-18): the
/// 401's challenge names the resource's metadata; that names the authorization server; whose metadata offers dynamic
/// registration and PKCE with S256. (3 Dec 2026: app/ answered a bare `Bearer`, so clients found no sign-in.)
#[laravel::test]
async fn an_mcp_client_finds_the_sign_in_from_the_401(app: Application) -> laravel::Result<()> {
    let refused = app
        .post("/mcp")
        .header("accept", "application/json, text/event-stream")
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "2" } } }))
        .await;
    refused.assert_status(401);
    let header =
        refused.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let params = bearer_params(&header);
    assert_eq!(params.get("scope").map(String::as_str), Some("mcp"), "{header}");
    assert!(!params.contains_key("error"), "no token is not an error: {header}");
    let metadata_url = url::Url::parse(params.get("resource_metadata").expect("resource_metadata")).expect("a URL");
    assert_eq!(metadata_url.path(), "/.well-known/oauth-protected-resource/mcp");

    let resource = app.get(metadata_url.path()).await;
    resource.assert_ok();
    let resource: serde_json::Value = resource.json();
    assert!(resource["resource"].as_str().is_some_and(|r| r.ends_with("/mcp")), "{resource}");
    let issuer =
        url::Url::parse(resource["authorization_servers"][0].as_str().expect("an authorization server")).unwrap();

    let server =
        app.get(format!("{}/.well-known/oauth-authorization-server", issuer.path().trim_end_matches('/'))).await;
    server.assert_ok();
    let server: serde_json::Value = server.json();
    for key in ["authorization_endpoint", "token_endpoint", "registration_endpoint"] {
        assert!(server[key].is_string(), "the authorization server's metadata has no {key}: {server}");
    }
    assert!(
        server["code_challenge_methods_supported"].as_array().is_some_and(|m| m.iter().any(|x| x == "S256")),
        "no PKCE S256: {server}"
    );
    Ok(())
}

#[laravel::test]
async fn numbers_sent_as_strings_are_read_as_numbers(app: Application) -> laravel::Result<()> {
    const TEST: &str = "numbers_sent_as_strings_are_read_as_numbers";
    let f = fixture().await?;
    let t = &f.project_token;
    let (err, r) = call(&app, TEST, t, "list_builds", json!({ "limit": "2" })).await;
    assert!(!err, "{r}");
    let (err, r) = call(&app, TEST, t, "list_builds", json!({ "limit": "lots" })).await;
    assert!(err && r.as_str().unwrap().contains("list_builds takes:"), "{r}");
    Ok(())
}

#[laravel::test]
async fn runs_a_build_from_uploaded_files(app: Application) -> laravel::Result<()> {
    const TEST: &str = "runs_a_build_from_uploaded_files";
    let f = fixture().await?;
    let t = &f.project_token;
    let (err, build) = call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{build}");
    assert_eq!(build["state"], "receiving");
    let text = "hello\nworld\n";
    stored(text).await?;
    let content = base64::engine::general_purpose::STANDARD.encode(text);
    let (err, up) = call(
        &app,
        TEST,
        t,
        "upload_snapshots",
        json!({ "build": 1, "files": [{ "name": "greeting", "content_base64": content, "filename": "greeting.txt" }] }),
    )
    .await;
    assert!(!err, "{up}");
    assert_eq!(up["snapshots"][0]["name"], "greeting");
    assert_eq!(up["snapshots"][0]["stored"], false);
    let (err, bad) = call(
        &app,
        TEST,
        t,
        "upload_snapshots",
        json!({ "build": "1", "files": [{ "name": "x", "content_base64": "%%%" }] }),
    )
    .await;
    assert!(err, "{bad}");
    let (err, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "#1" })).await;
    assert!(!err, "{done}");
    assert_ne!(done["state"], "receiving");

    // One text snapshot was sent and nothing was drawn or diffed: one snapshot check, one credit.
    let (_, build) = call(&app, TEST, t, "get_build", json!({ "build": "1" })).await;
    assert_eq!(build["state"], "completed", "{build}");
    assert_eq!(app::domain::credits::used_this_month(f.organization_id).await?, 1);
    // The usage history is the organization's people's to see (it names every project's builds).
    let (_, org) = call(&app, TEST, &f.user_token, "get_organization", json!({ "org": f.org })).await;
    assert_eq!(org["usage"]["credits_this_month"], 1, "{org}");
    assert_eq!(org["usage_history"][0]["credits"], 1, "{org}");
    Ok(())
}

/// Agents send a build as a number, a numeric string, "#N" or the build's id; every tool that takes a build reads
/// all four, and an argument it can't read gets the tool's real fields and an example call.
#[laravel::test]
async fn tools_that_take_a_build_read_every_form_and_explain_bad_arguments(app: Application) -> laravel::Result<()> {
    const TEST: &str = "tools_that_take_a_build_read_every_form_and_explain_bad_arguments";
    let f = fixture().await?;
    let t = &f.project_token;
    let (err, build) = call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{build}");
    let id = build["id"].as_str().unwrap().to_string();
    let forms = [json!(1), json!("1"), json!("#1"), json!(id)];
    for build in &forms {
        let calls = [
            ("get_build", json!({ "build": build })),
            ("get_snapshot", json!({ "build": build, "name": "missing" })),
            ("review", json!({ "build": build, "action": "approve" })),
            ("review_page", json!({ "build": build, "name": "missing", "position": 1, "action": "variant" })),
        ];
        for (tool, args) in calls {
            let (_, answer) = call(&app, TEST, t, tool, args).await;
            assert!(!answer.to_string().contains("no build"), "{tool} {build}: {answer}");
            assert!(!answer.to_string().contains("failed to deserialize"), "{tool} {build}: {answer}");
        }
    }
    let (err, done) = call(&app, TEST, t, "finalize_build", json!({ "build": id, "allow_empty": true })).await;
    assert!(!err, "{done}");

    let (err, unknown) = call(&app, TEST, t, "get_snapshot", json!({ "build_number": 1 })).await;
    assert!(err && unknown.as_str().unwrap().starts_with("get_snapshot doesn't take `build_number`."), "{unknown}");
    let (err, missing) = call(&app, TEST, t, "get_snapshot", json!({})).await;
    assert!(err, "{missing}");
    let text = missing.as_str().unwrap();
    assert!(text.contains("missing field `build`"), "{text}");
    assert!(text.contains("get_snapshot takes:"), "{text}");
    assert!(text.contains("- build (required; integer or string)"), "{text}");
    assert!(text.contains("- id (string): The snapshot's id"), "{text}");
    assert!(text.contains(r#"Example: {"build":8}"#), "{text}");
    let (err, wrong) = call(&app, TEST, t, "review", json!({ "build": true, "action": "approve" })).await;
    let text = wrong.as_str().unwrap();
    assert!(err && text.contains("review takes:\n- action (required; string)"), "{text}");
    assert!(text.contains(r#"Example: {"action":"<action>","build":8}"#), "{text}");
    Ok(())
}

#[laravel::test]
async fn get_build_pages_long_lists_and_get_snapshot_finds_a_unique_name_without_its_platform(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "get_build_pages_long_lists_and_get_snapshot_finds_a_unique_name_without_its_platform";
    use app::domain::{build_settings::BuildSettings, snapshots};
    let f = fixture().await?;
    let t = &f.project_token;
    let (err, created) = call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{created}");
    let project = app::models::Project::find_or_fail(f.project_id).await?;
    let build = app::domain::builds::find_by_ref(project.id, "1").await?.expect("build 1");
    let snap = |name: String, platform: &str| {
        serde_json::from_value::<snapshots::SnapshotParams>(json!({
            "name": name, "platform": platform, "kind": "text", "fingerprint": "c".repeat(64),
            "sha256": "d".repeat(64), "size": 2, "content_type": "text/plain",
        }))
        .unwrap()
    };
    let mut params: Vec<snapshots::SnapshotParams> =
        (0..35).map(|i| snap(format!("screenshots/home/{i:02}"), "chrome")).collect();
    params.extend((0..5).map(|i| snap(format!("api/{i}"), "")));
    params.push(snap("twice".into(), "chrome"));
    params.push(snap("twice".into(), "firefox"));
    let settings = BuildSettings::new(&project, &build).expect("the stored config validates");
    for p in &params {
        snapshots::register(&build, &settings, "test", p).await?.expect("registered");
    }

    let (err, got) = call(&app, TEST, t, "get_build", json!({ "build": "1", "include_unchanged": true })).await;
    assert!(!err, "{got}");
    assert_eq!(got["snapshots"].as_array().unwrap().len(), 30);
    assert_eq!(got["listed"], "1 to 30 of 42");
    assert_eq!(got["next_offset"], 30);
    let groups = got["groups"].as_array().unwrap();
    assert!(groups.iter().any(|g| g["prefix"] == "screenshots/home/" && g["count"] == 35), "{groups:?}");
    assert!(got["snapshots"][0]["url"].as_str().unwrap().contains("/builds/1/snapshots/"));
    let (_, rest) =
        call(&app, TEST, t, "get_build", json!({ "build": "1", "include_unchanged": true, "offset": 30 })).await;
    assert_eq!(rest["snapshots"].as_array().unwrap().len(), 12);
    assert!(rest["next_offset"].is_null());

    // Only some states, and only some fields: a misspelt field is named (sc-8891)
    let state = got["snapshots"][0]["state"].clone();
    let only = json!({ "build": "1", "states": state, "fields": "name,state,title", "limit": 200 });
    let (err, lean) = call(&app, TEST, t, "get_build", only).await;
    assert!(!err, "{lean}");
    let listed = lean["snapshots"].as_array().unwrap();
    assert_eq!(listed.len(), 42, "every snapshot is {state}");
    assert!(listed.iter().all(|s| s.as_object().unwrap().keys().collect::<Vec<_>>() == ["name", "state"]), "{lean}");
    assert_eq!(lean["unknown_fields"], json!(["title"]));
    let (_, none) = call(&app, TEST, t, "get_build", json!({ "build": "1", "states": "removed" })).await;
    assert_eq!(none["snapshots"], json!([]));

    // A name on two platforms needs one; a wrong platform says which there are.
    let (err, e) = call(&app, TEST, t, "get_snapshot", json!({ "build": "1", "name": "twice" })).await;
    assert!(err && e.to_string().contains("several platforms"), "{e}");
    let (err, e) =
        call(&app, TEST, t, "get_snapshot", json!({ "build": "1", "name": "api/1", "platform": "chrome" })).await;
    assert!(err && e.to_string().contains("no platform"), "{e}");
    let (err, e) = call(&app, TEST, t, "get_snapshot", json!({ "build": "1", "name": "missing" })).await;
    assert!(err && e.to_string().contains("no snapshot"), "{e}");

    // A build number as a number, and a snapshot by the id get_build lists (no platform needed).
    let (err, by_number) = call(&app, TEST, t, "get_build", json!({ "build": 1, "include_unchanged": true })).await;
    assert!(!err, "{by_number}");
    let twice = by_number["snapshots"]
        .as_array()
        .unwrap()
        .iter()
        .chain(rest["snapshots"].as_array().unwrap())
        .find(|s| s["name"] == "twice")
        .unwrap()
        .clone();
    let (err, one) = call(&app, TEST, t, "get_snapshot", json!({ "build": 1, "id": twice["id"] })).await;
    assert!(!err, "{one}");
    let (err, one) = call(&app, TEST, t, "get_snapshot", json!({ "build": "#1", "name": twice["id"] })).await;
    assert!(!err, "{one}");
    Ok(())
}

#[laravel::test]
async fn get_build_lists_fewer_than_asked_when_that_many_would_not_fit_an_agents_context(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "get_build_lists_fewer_than_asked_when_that_many_would_not_fit_an_agents_context";
    use app::domain::{build_settings::BuildSettings, snapshots};
    let f = fixture().await?;
    let t = &f.project_token;
    let (err, created) = call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{created}");
    let project = app::models::Project::find_or_fail(f.project_id).await?;
    let build = app::domain::builds::find_by_ref(project.id, "1").await?.expect("build 1");
    let settings = BuildSettings::new(&project, &build).expect("the stored config validates");
    for i in 0..200 {
        let p = serde_json::from_value::<snapshots::SnapshotParams>(json!({
            "name": format!("screenshots/checkout/{}/{i:03}", "a-long-story-name-".repeat(6)), "platform": "chrome",
            "kind": "text", "fingerprint": "c".repeat(64), "sha256": "d".repeat(64), "size": 2,
            "content_type": "text/plain",
        }))
        .unwrap();
        snapshots::register(&build, &settings, "test", &p).await?.expect("registered");
    }
    // Not through `call`: these answers are too long to keep as golden files
    let ask = |offset: usize| {
        let args = json!({ "build": 1, "include_unchanged": true, "limit": 200, "offset": offset });
        app.post("/mcp")
            .header("authorization", format!("Bearer {t}"))
            .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "get_build", "arguments": args } }))
            .header("accept", "application/json, text/event-stream")
    };
    let answer = |r: laravel::testing::TestResponse| r.json()["result"]["structuredContent"].clone();
    let got = answer(ask(0).await);
    assert!(got.to_string().len() <= 40_000, "{} characters", got.to_string().len());
    let shown = got["snapshots"].as_array().unwrap().len();
    assert!((1..200).contains(&shown), "{shown}");
    assert_eq!(got["listed"], format!("1 to {shown} of 200"));
    assert_eq!(got["next_offset"], shown);
    assert!(got["listed_note"].as_str().unwrap().contains(&format!("offset: {shown}")), "{}", got["listed_note"]);
    let next = answer(ask(shown).await);
    assert_eq!(next["listed"].as_str().unwrap().split(' ').next(), Some((shown + 1).to_string().as_str()));
    Ok(())
}

#[laravel::test]
async fn takes_feedback_and_says_what_a_bad_report_is_missing(app: Application) -> laravel::Result<()> {
    const TEST: &str = "takes_feedback_and_says_what_a_bad_report_is_missing";
    let f = fixture().await?;
    let report = json!({
        "action": "feedback", "title": "Diff regions cover the whole page", "kind": "confusing",
        "description": "A tiled watermark outlines every region. Token vci_abcdefghijklmnopqrstuvwxyz0123 leaked here.",
        "impact": "friction", "idempotency_key": "k1",
    });
    let (err, first) = call(&app, TEST, &f.user_token, "support_send", report.clone()).await;
    assert!(!err, "{first}");
    assert!(first["feedback"]["id"].as_str().unwrap().starts_with("fb_"));
    assert_eq!(first["duplicate"], false);
    assert!(first["follow_up"].as_str().unwrap().starts_with("Nobody replies"));
    let (_, again) = call(&app, TEST, &f.user_token, "support_send", report).await;
    assert_eq!(again["duplicate"], true);
    assert_eq!(again["feedback"]["id"], first["feedback"]["id"]);

    let stored = Feedback::query().first().await?.expect("the feedback");
    assert!(stored.description.contains("[redacted]"), "{}", stored.description);
    assert!(!stored.description.contains("vci_abc"));
    assert_eq!(stored.channel, "mcp");

    let (err, msg) = call(
        &app,
        TEST,
        &f.project_token,
        "support_send",
        json!({ "action": "feedback", "title": "Something", "description": "x" }),
    )
    .await;
    assert!(err);
    let msg = msg.as_str().unwrap();
    assert!(msg.contains("needs title (3 to 200 characters), kind"), "{msg}");
    assert!(msg.contains("kind is missing"), "{msg}");

    let auth = format!("Bearer {}", f.project_token);
    app.post("/api/v1/support/feedback")
        .header("authorization", &auth)
        .json(json!({ "title": "CLI install", "kind": "docs", "description": "The README is out of date." }))
        .await
        .assert_ok();
    app.post("/api/v1/support/feedback")
        .header("authorization", &auth)
        .json(json!({ "title": "x" }))
        .await
        .assert_status(400);
    Ok(())
}

#[laravel::test]
async fn get_skill_lists_the_skills_and_returns_one(app: Application) -> laravel::Result<()> {
    const TEST: &str = "get_skill_lists_the_skills_and_returns_one";
    let f = fixture().await?;
    let (err, list) = call(&app, TEST, &f.project_token, "get_skill", json!({})).await;
    assert!(!err, "{list}");
    let names: Vec<&str> = list["skills"].as_array().unwrap().iter().filter_map(|s| s["name"].as_str()).collect();
    assert!(names.contains(&"visualci") && names.contains(&"visualci-jenkins"), "{names:?}");

    let (err, skill) = call(&app, TEST, &f.project_token, "get_skill", json!({ "name": "visualci-jenkins" })).await;
    assert!(!err, "{skill}");
    assert!(skill.as_str().unwrap().contains("# Jenkins"), "{skill}");

    let (err, missing) = call(&app, TEST, &f.project_token, "get_skill", json!({ "name": "nope" })).await;
    assert!(err, "{missing}");
    Ok(())
}

#[laravel::test]
async fn agents_comment_on_snapshots_and_resolve_threads(app: Application) -> laravel::Result<()> {
    const TEST: &str = "agents_comment_on_snapshots_and_resolve_threads";
    let f = fixture().await?;
    let t = &f.project_token;
    let (err, build) = call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "feat" })).await;
    assert!(!err, "{build}");
    let text = "hello\n";
    stored(text).await?;
    let content = base64::engine::general_purpose::STANDARD.encode(text);
    let (err, up) = call(
        &app,
        TEST,
        t,
        "upload_snapshots",
        json!({ "build": 1, "files": [{ "name": "greeting", "content_base64": content, "filename": "greeting.txt" }] }),
    )
    .await;
    assert!(!err, "{up}");

    let (err, started) = call(
        &app,
        TEST,
        t,
        "post_comment",
        json!({ "build": 1, "snapshot": "greeting", "page": 0, "anchor": { "kind": "point", "x": 20, "y": 30 },
            "body": "Is this greeting **meant** to change?" }),
    )
    .await;
    assert!(!err, "{started}");
    let thread = started["thread"].as_str().unwrap().to_string();
    let (err, bad) = call(
        &app,
        TEST,
        t,
        "post_comment",
        json!({ "build": 1, "snapshot": "greeting", "anchor": { "kind": "point", "x": -2, "y": 0 }, "body": "x" }),
    )
    .await;
    assert!(err && bad.to_string().contains("pixels from the image's top left"), "{bad}");

    let (err, listed) = call(&app, TEST, t, "list_comments", json!({ "build": 1 })).await;
    assert!(!err, "{listed}");
    assert_eq!(listed["branch"], "feat");
    let first = &listed["threads"][0];
    assert_eq!(first["snapshot"], "greeting");
    assert_eq!(first["anchor"]["kind"], "point");
    assert_eq!(first["comments"][0]["author"]["kind"], "agent", "{first}");
    let comment = first["comments"][0]["id"].as_str().unwrap().to_string();

    let (err, edited) =
        call(&app, TEST, t, "update_comment", json!({ "comment": comment, "body": "Is this change meant?" })).await;
    assert!(!err && edited["body"] == "Is this change meant?", "{edited}");
    let (err, _) = call(&app, TEST, t, "post_comment", json!({ "build": 1, "thread": thread, "body": "Yes." })).await;
    assert!(!err);
    let (_, b) = call(&app, TEST, t, "get_build", json!({ "build": 1, "include_unchanged": true })).await;
    assert_eq!(b["open_comment_threads"].as_array().map(Vec::len), Some(1), "{b}");
    let (_, me) = call(&app, TEST, t, "whoami", json!({})).await;
    assert_eq!(me["open_comment_threads"][0]["branch"], "feat", "{me}");

    let (err, r) = call(&app, TEST, t, "resolve_comment", json!({ "thread": thread })).await;
    assert!(!err && r["resolved"] == true, "{r}");
    let (_, listed) = call(&app, TEST, t, "list_comments", json!({ "build": 1 })).await;
    assert_eq!(listed["threads"], json!([]), "resolved threads are left out by default");
    let (_, listed) = call(&app, TEST, t, "list_comments", json!({ "build": 1, "include_resolved": true })).await;
    assert_eq!(listed["threads"][0]["resolved"], true);

    let (err, d) = call(&app, TEST, t, "delete_comment", json!({ "comment": comment })).await;
    assert!(!err && d["thread_deleted"] == false, "{d}");
    let (err, _) = call(&app, TEST, t, "review", json!({ "build": 1, "action": "approve", "comment": "nope" })).await;
    assert!(err, "a comment goes with reject");

    // `note` is an argument of `review` (its use is tested in comments.rs, on a finished build).
    let (err, r) = call(&app, TEST, t, "review", json!({ "build": 1, "action": "approve", "note": "why" })).await;
    assert!(err && r.to_string().contains("finalize"), "the build isn't finished, but the note was read: {r}");
    Ok(())
}

/// Every tool's argument help says what it takes, and an argument a tool doesn't take is refused, naming it.
#[laravel::test]
async fn every_tool_refuses_arguments_it_does_not_take(app: Application) -> laravel::Result<()> {
    const TEST: &str = "every_tool_refuses_arguments_it_does_not_take";
    let f = fixture().await?;
    let auth = format!("Bearer {}", f.user_token);
    let list = app
        .post("/mcp")
        .header("authorization", &auth)
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .header("accept", "application/json, text/event-stream")
        .await
        .json()
        .clone();
    let tools = list["result"]["tools"].as_array().expect("a tools list").clone();
    assert!(tools.len() >= 17, "{}", tools.len());
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{name} says it takes nothing else");
        let response = app
            .post("/mcp")
            .header("authorization", &auth)
            .json(json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": name, "arguments": { "not_an_argument": 1 } },
            }))
            .header("accept", "application/json, text/event-stream")
            .await
            .json()
            .clone();
        let result = &response["result"];
        assert_eq!(result["isError"], true, "{name}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        assert!(text.starts_with(&format!("{name} doesn't take `not_an_argument`.")), "{name}: {text}");
        assert!(text.contains(&format!("{name} takes:")) && text.contains("Example:"), "{name}: {text}");
    }
    // A misspelt argument: refused, naming it, never silently dropped.
    let (err, text) =
        call(&app, TEST, &f.user_token, "review", json!({ "build": 1, "action": "approve", "notes": "x" })).await;
    assert!(err && text.as_str().unwrap().contains("doesn't take `notes`"), "{text}");
    Ok(())
}

/// A project token reaches its own project and nothing else. (Today's test also checks create_organization and
/// get_project, which come with the organization tools.)
#[laravel::test]
async fn a_project_token_reaches_only_its_project(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_project_token_reaches_only_its_project";
    let f = fixture().await?;
    let (err, builds) = call(&app, TEST, &f.project_token, "list_builds", json!({})).await;
    assert!(!err, "{builds}");
    let other = format!("{}/shots", f.org);
    let (err, msg) = call(&app, TEST, &f.project_token, "list_builds", json!({ "project": other })).await;
    assert!(err, "{msg}");
    // A person's token outside the organization doesn't see it either, nor its builds' tools.
    let stranger =
        create!(User { pid: laravel::str::uuid7(), name: "stranger", email: "stranger@example.com", staff: false })
            .await?;
    let theirs = token("user_tokens", stranger.id, "agent", "vcu").await?;
    let project = format!("{}/pdfs", f.org);
    for (tool, args) in [
        ("list_builds", json!({ "project": project })),
        ("get_build", json!({ "project": project, "build": 1 })),
        ("review", json!({ "project": project, "build": 1, "action": "approve" })),
        ("create_build", json!({ "project": project, "commit": "a", "branch": "b" })),
    ] {
        let response = app
            .post("/mcp")
            .header("authorization", format!("Bearer {theirs}"))
            .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }))
            .header("accept", "application/json, text/event-stream")
            .await
            .json()
            .clone();
        let text = response["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string();
        assert!(response["result"]["isError"] == true && text.contains("that you can see"), "{tool}: {text}");
    }
    Ok(())
}

/// With "Tokens can approve" off, a project token can't approve, accept a variant or ignore a change; it can still
/// reject. A person's token can turn it off and on.
#[laravel::test]
async fn a_project_can_keep_approving_with_people(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_project_can_keep_approving_with_people";
    let f = fixture().await?;
    let project = format!("{}/pdfs", f.org);
    let (err, s) =
        call(&app, TEST, &f.user_token, "update_project", json!({ "project": project, "tokens_can_approve": false }))
            .await;
    assert!(!err && s["settings"]["tokens_can_approve"] == false, "{s}");
    let t = &f.project_token;
    let (err, r) = call(&app, TEST, t, "review", json!({ "build": 1, "action": "approve" })).await;
    assert!(err && r.to_string().contains("a project token can't approve"), "{r}");
    let (err, r) =
        call(&app, TEST, t, "review_page", json!({ "build": 1, "name": "x", "position": 0, "action": "ignore" })).await;
    assert!(err && r.to_string().contains("a project token can't approve"), "{r}");
    // Rejecting isn't approving: it reaches the build (there's none here).
    let (err, r) = call(&app, TEST, t, "review", json!({ "build": 1, "action": "reject" })).await;
    assert!(err && r.to_string().contains("no build"), "{r}");
    Ok(())
}

/// What the MCP TypeScript SDK checks (Executor and other clients built on it refuse the whole list otherwise): each
/// schema is an object, every property's schema is an object with a type, and arrays name their items' type.
fn check_schema(path: &str, schema: &Value) {
    assert!(schema.is_object(), "{path} isn't an object: {schema}");
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        for (name, prop) in props {
            assert!(prop.is_object(), "{path}.{name} isn't an object: {prop}");
            assert!(prop.get("type").is_some() || prop.get("anyOf").is_some(), "{path}.{name} has no type: {prop}");
            check_schema(&format!("{path}.{name}"), prop);
        }
    }
    if let Some(items) = schema.get("items") {
        assert!(items.get("type").is_some(), "{path}[] has no type: {items}");
        check_schema(&format!("{path}[]"), items);
    }
}

#[laravel::test]
async fn lists_the_tools_each_kind_of_token_can_use(app: Application) -> laravel::Result<()> {
    const TEST: &str = "lists_the_tools_each_kind_of_token_can_use";
    let f = fixture().await?;
    for (kind, token) in [("user", &f.user_token), ("project", &f.project_token)] {
        let response = app
            .post("/mcp")
            .header("authorization", format!("Bearer {token}"))
            .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .header("accept", "application/json, text/event-stream")
            .await;
        response.assert_ok();
        let result = response.json()["result"].clone();
        let tools = result["tools"].as_array().expect("a tools list");
        assert!(!tools.is_empty());
        for tool in tools {
            for key in ["inputSchema", "outputSchema"] {
                let Some(schema) = tool.get(key) else { continue };
                assert_eq!(schema["type"], "object", "{} {key}", tool["name"]);
                check_schema(&format!("{} {key}", tool["name"]), schema);
            }
        }
        golden::check("mcp", TEST, &format!("tools-list-{kind}-token"), &result);
    }
    Ok(())
}

/// `list_builds` answers one short line per build (sc-8891): what tells builds apart, and their changes in a few words;
/// get_build has the rest.
#[laravel::test]
async fn list_builds_answers_one_short_line_per_build(app: Application) -> laravel::Result<()> {
    const TEST: &str = "list_builds_answers_one_short_line_per_build";
    let f = fixture().await?;
    let t = &f.project_token;
    call(&app, TEST, t, "create_build", json!({ "commit": "a1b2c3d4e5f60718293a", "branch": "main" })).await;
    let (err, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "1", "allow_empty": true })).await;
    assert!(!err, "{done}");
    call(
        &app,
        TEST,
        t,
        "create_build",
        json!({ "commit": "b2c3d4e5f6", "branch": "feat", "pr_number": 7, "name": "docs" }),
    )
    .await;
    let (err, list) = call(&app, TEST, t, "list_builds", json!({})).await;
    assert!(!err, "{list}");
    let builds = list["builds"].as_array().unwrap();
    assert_eq!(builds.len(), 2);
    assert_eq!(builds[0]["name"], "docs", "a suite's name shows when it isn't the default: {list}");
    assert!(builds[1].get("name").is_none() && builds[1].get("mode").is_none(), "{list}");
    assert_eq!(builds[1]["commit"], "a1b2c3d4e5f60718293a", "the whole commit, to compare with HEAD");
    assert_eq!(builds[1]["stats"], json!({ "changed": 0, "added": 0, "removed": 0, "unchanged": 0, "failed": 0 }));
    assert!(builds[1]["blocked"].is_null(), "{list}");
    assert_eq!(builds[1]["changes"], "unchanged");
    assert_eq!(builds[0]["changes"], "not compared", "still receiving");
    for left_out in ["environment_info", "reviews", "groups", "ci_mode", "passed", "warnings"] {
        assert!(builds[0].get(left_out).is_none(), "{left_out} is get_build's: {list}");
    }
    Ok(())
}

/// `list_builds` filters by state, `timed_out` for a build closed because nothing arrived for the project's receive
/// timeout (sc-8896), and its line says so; `failed` leaves timed-out builds out.
#[laravel::test]
async fn list_builds_filters_by_state_and_marks_timed_out_builds(app: Application) -> laravel::Result<()> {
    const TEST: &str = "list_builds_filters_by_state_and_marks_timed_out_builds";
    let f = fixture().await?;
    let t = &f.project_token;
    for commit in ["a1b2c3", "b2c3d4", "c3d4e5"] {
        call(&app, TEST, t, "create_build", json!({ "commit": commit, "branch": "main" })).await;
    }
    let project_id = f.project_id;
    db::query!(
        "UPDATE builds SET updated_at = now() - interval '61 minutes', created_at = now() - interval '61 minutes' \
         WHERE project_id = {project_id} AND number = 1"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE builds SET state = 'failed', conclusion = 'failed', error = 'out of credits', \
           error_code = 'out_of_credits' WHERE project_id = {project_id} AND number = 2"
    )
    .update()
    .await?;
    app::domain::processing::expire_abandoned(Some(project_id)).await?;
    let numbers = |list: &Value| -> Vec<i64> {
        list["builds"].as_array().unwrap().iter().map(|b| b["number"].as_i64().unwrap()).collect()
    };
    let (err, timed_out) = call(&app, TEST, t, "list_builds", json!({ "state": "timed_out" })).await;
    assert!(!err, "{timed_out}");
    assert_eq!(numbers(&timed_out), [1]);
    assert_eq!(timed_out["builds"][0]["timed_out"], true);
    assert_eq!(timed_out["builds"][0]["error_code"], "timed_out");
    let (_, failed) = call(&app, TEST, t, "list_builds", json!({ "state": "failed" })).await;
    assert_eq!(numbers(&failed), [2], "timed out isn't counted as failed: {failed}");
    assert!(failed["builds"][0].get("timed_out").is_none(), "{failed}");
    assert_eq!(failed["builds"][0]["error_code"], "out_of_credits");
    let (_, receiving) = call(&app, TEST, t, "list_builds", json!({ "state": "receiving" })).await;
    assert_eq!(numbers(&receiving), [3]);
    let (_, all) = call(&app, TEST, t, "list_builds", json!({})).await;
    assert_eq!(numbers(&all), [3, 2, 1]);
    let (err, bad) = call(&app, TEST, t, "list_builds", json!({ "state": "stuck" })).await;
    assert!(err, "an unknown state is refused: {bad}");
    let (err, build) = call(&app, TEST, t, "get_build", json!({ "build": 1 })).await;
    assert!(!err, "{build}");
    assert_eq!((build["timed_out"].as_bool(), build["error_code"].as_str()), (Some(true), Some("timed_out")));
    Ok(())
}

/// A build's images download as one archive, built in the background (inline in tests): the answer says its state and,
/// when ready, its URL. (New: today's server has no golden for download_build.)
#[laravel::test]
async fn download_build_builds_an_archive_and_says_its_state(app: Application) -> laravel::Result<()> {
    const TEST: &str = "download_build_builds_an_archive_and_says_its_state";
    app::testing::fixtures::blob_store().await?;
    let f = fixture().await?;
    let t = &f.project_token;
    call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    let (err, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "1", "allow_empty": true })).await;
    assert!(!err, "{done}");
    let (err, d) = call(&app, TEST, t, "download_build", json!({ "build": "1", "state": "all" })).await;
    assert!(!err, "{d}");
    assert_eq!(d["state"], "ready", "{d}");
    assert!(d["url"].is_string(), "{d}");
    assert_eq!(d["summary"]["snapshots"], 0, "{d}");
    let (err, r) = call(&app, TEST, t, "download_build", json!({ "build": "1", "state": "new" })).await;
    assert!(err && r.to_string().contains("state must be one of"), "{r}");
    let (err, r) = call(&app, TEST, t, "download_build", json!({ "build": "9" })).await;
    assert!(err && r.to_string().contains("no build"), "{r}");
    Ok(())
}

/// VISUALCI-PROD-SERVER-7: download_build waited 50 seconds for a big archive, past the request's 30-second limit, and
/// the agent got a cut connection. While the worker hasn't finished it, the answer comes within the wait and says it's
/// still building, with its progress, and isn't an error.
#[laravel::test]
async fn download_build_answers_building_with_its_progress(app: Application) -> laravel::Result<()> {
    const TEST: &str = "download_build_answers_building_with_its_progress";
    app::testing::fixtures::blob_store().await?;
    let f = fixture().await?;
    let t = &f.project_token;
    call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    let (err, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "1", "allow_empty": true })).await;
    assert!(!err, "{done}");

    // No worker runs it.
    let _queue = laravel::queue::fake();
    let args = json!({ "build": "1", "state": "all", "wait": 0 });
    let (err, d) = call(&app, TEST, t, "download_build", args.clone()).await;
    assert!(!err, "{d}");
    assert_eq!(d["state"], "pending", "{d}");
    assert_eq!(d["progress"], json!({ "files": 0, "total": null }), "{d}");
    assert!(d["message"].as_str().unwrap().contains("waiting for a worker"), "{d}");

    // Part-way through.
    db::query!("UPDATE downloads SET state = 'building', files_done = 120, files_total = 1735").update().await?;
    let (err, d) = call(&app, TEST, t, "download_build", args).await;
    assert!(!err, "{d}");
    assert_eq!(d["progress"], json!({ "files": 120, "total": 1735 }), "{d}");
    assert!(d["message"].as_str().unwrap().contains("120 of 1735 files written"), "{d}");
    assert!(d["message"].as_str().unwrap().contains("Call download_build again"), "{d}");
    Ok(())
}

/// Retrying failed snapshots takes a reviewer's permission: a project token (CI) may, a read-only member may not.
#[laravel::test]
async fn retry_failed_takes_the_reviewers_permission(app: Application) -> laravel::Result<()> {
    const TEST: &str = "retry_failed_takes_the_reviewers_permission";
    let f = fixture().await?;
    let (err, r) = call(&app, TEST, &f.project_token, "retry_failed", json!({ "build": 99 })).await;
    assert!(err && r.to_string().contains("no build 99"), "past the permission check: {r}");
    let email = format!("{}@example.com", laravel::str::uuid7());
    let reader = create!(User { pid: laravel::str::uuid7(), name: "reader", email: email, staff: false }).await?;
    let org = Organization::find_or_fail(f.organization_id).await?;
    app::testing::fixtures::member(&org, &reader, "read").await?;
    let token = token("user_tokens", reader.id, "mine", "vcu").await?;
    let args = json!({ "project": format!("{}/pdfs", f.org), "build": 99 });
    let (err, r) = call(&app, TEST, &token, "retry_failed", args).await;
    assert!(err && r.to_string().contains("retry builds"), "{r}");
    Ok(())
}

/// A project's webhook is a person's to set: a project token sits in CI, often where a pull request's jobs can read
/// it, and with it anyone could send the project's build events to their own server.
#[laravel::test]
async fn only_a_person_sets_the_project_webhook(app: Application) -> laravel::Result<()> {
    const TEST: &str = "only_a_person_sets_the_project_webhook";
    let f = fixture().await?;
    let hook = json!({ "webhook_url": "https://hooks.example.com/visualci", "webhook_secret": "a-secret-of-16-chars" });
    let (err, refused) = call(&app, TEST, &f.project_token, "update_project", hook.clone()).await;
    assert!(err && refused.to_string().contains("not a project token"), "{refused}");
    let (err, secret_only) =
        call(&app, TEST, &f.project_token, "update_project", json!({ "webhook_secret": "a-secret-of-16-chars" })).await;
    assert!(err, "{secret_only}");
    let project_id = f.project_id;
    let url: Option<String> =
        db::query!("SELECT webhook_url FROM projects WHERE id = {project_id}").scalar().await?.flatten();
    assert_eq!(url, None, "a project token set the webhook");
    let mut args = hook;
    args["project"] = json!(format!("{}/pdfs", f.org));
    let (err, set) = call(&app, TEST, &f.user_token, "update_project", args).await;
    assert!(!err, "{set}");
    // The Slack webhook for review reminders too: its posts link to the project's builds
    let slack = json!({ "slack_webhook_url": "https://hooks.slack.com/services/T0/B0/secretpart1234" });
    let (err, refused) = call(&app, TEST, &f.project_token, "update_project", slack.clone()).await;
    assert!(err && refused.to_string().contains("not a project token"), "{refused}");
    let mut args = slack;
    args["project"] = json!(format!("{}/pdfs", f.org));
    let (err, set) = call(&app, TEST, &f.user_token, "update_project", args).await;
    assert!(!err, "{set}");
    assert_eq!(set["settings"]["slack_webhook"]["url_ends_with"], "1234", "{set}");
    assert!(!set.to_string().contains("secretpart"), "the URL is never shown: {set}");
    Ok(())
}

/// A build says where it stands in one word, `result` (stranger run 5, sc-11121: an approved build read "changes", so
/// the agent couldn't tell it was done): a suite's first build is the `baseline`, a later one with a change
/// `needs_review`, and `approved` once it's approved, while `conclusion` still says what the comparison found.
#[laravel::test]
async fn a_build_says_where_it_stands_and_reads_approved_once_approved(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_build_says_where_it_stands_and_reads_approved_once_approved";
    let f = fixture().await?;
    let t = &f.project_token;
    for (number, text) in [(1, "hello\n"), (2, "hello\nworld\n")] {
        let (err, build) =
            call(&app, TEST, t, "create_build", json!({ "commit": format!("c{number}"), "branch": "main" })).await;
        assert!(!err, "{build}");
        stored(text).await?;
        let content = base64::engine::general_purpose::STANDARD.encode(text);
        let file = json!({ "name": "greeting", "content_base64": content, "filename": "greeting.txt" });
        let (err, up) = call(&app, TEST, t, "upload_snapshots", json!({ "build": number, "files": [file] })).await;
        assert!(!err, "{up}");
        let (err, done) = call(&app, TEST, t, "finalize_build", json!({ "build": number })).await;
        assert!(!err, "{done}");
    }
    let (_, first) = call(&app, TEST, t, "get_build", json!({ "build": 1 })).await;
    assert_eq!(first["result"], "baseline", "{first}");
    let (_, second) = call(&app, TEST, t, "get_build", json!({ "build": 2 })).await;
    assert_eq!((&second["result"], &second["conclusion"]), (&json!("needs_review"), &json!("changes")), "{second}");

    let (err, reviewed) = call(&app, TEST, t, "review", json!({ "build": 2, "action": "approve" })).await;
    assert!(!err, "{reviewed}");
    let (_, second) = call(&app, TEST, t, "get_build", json!({ "build": 2 })).await;
    assert_eq!((&second["result"], &second["conclusion"]), (&json!("approved"), &json!("changes")), "{second}");
    let (_, list) = call(&app, TEST, t, "list_builds", json!({})).await;
    assert_eq!(list["builds"][0]["result"], "approved", "{list}");
    assert_eq!(list["builds"][1]["result"], "baseline", "{list}");
    Ok(())
}
