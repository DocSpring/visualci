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
    let n = {
        let mut calls = CALLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = calls.get_or_insert_with(HashMap::new).entry(format!("{test}/{tool}")).or_insert(0);
        *n += 1;
        *n
    };
    let name = if n == 1 { tool.to_string() } else { format!("{tool}-{n}") };
    golden::check("mcp", test, &name, &json!({ "arguments": args, "result": result }));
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

async fn set_plan(organization_id: i64, plan: &str) -> laravel::Result<()> {
    db::query!("UPDATE organizations SET plan = {plan} WHERE id = {organization_id}").update().await?;
    Ok(())
}

#[laravel::test]
async fn a_free_organization_over_its_allowance_gets_a_failed_build_that_says_why(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "a_free_organization_over_its_allowance_gets_a_failed_build_that_says_why";
    use app::domain::credits;
    let f = fixture().await?;
    credits::spend(f.organization_id, 25_000, "build", Some("earlier builds"), None, None).await?;
    let t = &f.project_token;
    // Out of credits from the start: whoami and the new build say so, with what fixes it.
    let (_, me) = call(&app, TEST, t, "whoami", json!({})).await;
    assert_eq!(me["blocked"]["reason"], "out_of_credits", "{me}");
    let (_, created) = call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert_eq!(created["blocked"]["reason"], "out_of_credits", "{created}");
    let (err, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "1" })).await;
    assert!(!err, "{done}");
    assert_eq!(done["state"], "failed");
    assert!(done["error"].as_str().unwrap().contains("this month's 25,000 credits on the Free plan"), "{done}");
    let blocked = &done["blocked"];
    assert_eq!(blocked["credits_used"], 25_000, "{blocked}");
    assert_eq!(blocked["credits_limit"], 25_000);
    assert_eq!(blocked["fixes"][0]["action"], "upgrade");
    assert!(blocked["fixes"][0]["url"].as_str().unwrap().ends_with(&format!("/{}/billing", f.org)), "{blocked}");
    let message = blocked["message"].as_str().unwrap();
    assert!(message.contains("is out of VisualCI credits until") && message.contains("upgrade to Team"), "{message}");
    assert!(blocked["renews_at"].is_string());

    // On Team the same usage is fine.
    set_plan(f.organization_id, "team").await?;
    call(&app, TEST, t, "create_build", json!({ "commit": "def", "branch": "main" })).await;
    let (_, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "2", "allow_empty": true })).await;
    assert_ne!(done["state"], "failed", "{done}");
    assert!(done["blocked"].is_null(), "{done}");
    // The build that stopped says the organization has credits again.
    let (_, first) = call(&app, TEST, t, "get_build", json!({ "build": "1" })).await;
    assert_eq!(first["blocked"]["resolved"], true, "{first}");
    let (_, me) = call(&app, TEST, t, "whoami", json!({})).await;
    assert!(me["blocked"].is_null(), "{me}");
    Ok(())
}

#[laravel::test]
async fn staff_plan_records_usage_but_never_runs_out(app: Application) -> laravel::Result<()> {
    const TEST: &str = "staff_plan_records_usage_but_never_runs_out";
    use app::domain::credits;
    let f = fixture().await?;
    set_plan(f.organization_id, "staff").await?;
    // Far past any allowance: pack credits untouched, usage still recorded, never out of credits.
    credits::spend(f.organization_id, 50_000_000, "build", None, None, None).await?;
    let o = Organization::find_or_fail(f.organization_id).await?;
    assert_eq!(o.credits_balance, 0);
    assert_eq!(credits::used_this_month(o.id).await?, 50_000_000);
    assert!(!credits::out_of_credits(&o).await?);
    let usage = credits::usage(&o).await?;
    assert_eq!(usage["unlimited"], true);
    assert_eq!(usage["out_of_credits"], false);
    assert_eq!(usage["plan"]["id"], "staff", "{usage}");

    // Builds still finish.
    let t = &f.project_token;
    call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    let (_, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "1", "allow_empty": true })).await;
    assert_ne!(done["state"], "failed", "{done}");
    Ok(())
}

#[laravel::test]
async fn team_uses_its_allowance_first_then_pack_credits_and_stops_when_both_run_out(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "team_uses_its_allowance_first_then_pack_credits_and_stops_when_both_run_out";
    use app::domain::credits;
    let f = fixture().await?;
    let id = f.organization_id;
    set_plan(id, "team").await?;

    // Within the allowance, pack credits aren't touched.
    assert!(credits::add_purchased_credits(id, 500_000, "packs: cs_1").await?);
    assert!(!credits::add_purchased_credits(id, 500_000, "packs: cs_1").await?);
    credits::spend(id, 900_000, "build", None, None, None).await?;
    assert_eq!(Organization::find_or_fail(id).await?.credits_balance, 500_000);

    // Past it, the rest comes from packs.
    credits::spend(id, 300_000, "build", None, None, None).await?;
    let o = Organization::find_or_fail(id).await?;
    assert_eq!(o.credits_balance, 300_000);
    assert_eq!(credits::credits_left(&o).await?, 300_000);
    assert!(!credits::out_of_credits(&o).await?);

    // With both used up (and no Stripe here to reload), finalizing fails the build and says what to do.
    credits::spend(id, 300_000, "build", None, None, None).await?;
    let o = Organization::find_or_fail(id).await?;
    assert!(credits::out_of_credits(&o).await?);
    let usage = credits::usage(&o).await?;
    assert_eq!(usage["out_of_credits"], true);
    assert_eq!(usage["pack_credits"], 0);
    let t = &f.project_token;
    call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    let (_, done) = call(&app, TEST, t, "finalize_build", json!({ "build": "1" })).await;
    assert_eq!(done["state"], "failed", "{done}");
    assert!(done["error"].as_str().unwrap().contains("Buy a credit pack"), "{done}");
    let actions: Vec<&str> =
        done["blocked"]["fixes"].as_array().unwrap().iter().filter_map(|f| f["action"].as_str()).collect();
    assert_eq!(actions, ["buy_pack", "turn_on_auto_buy"], "{done}");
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

#[laravel::test]
async fn a_personal_token_manages_organizations_projects_and_tokens(app: Application) -> laravel::Result<()> {
    Box::pin(personal_token_manages(app)).await
}

async fn personal_token_manages(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_personal_token_manages_organizations_projects_and_tokens";
    let f = fixture().await?;
    let t = &f.user_token;

    let (err, me) = call(&app, TEST, t, "whoami", json!({})).await;
    assert!(!err);
    assert_eq!(me["kind"], "user");
    assert_eq!(me["organizations"][0]["projects"].as_array().unwrap().len(), 2);
    assert_eq!(me["via"], json!({ "source": "personal_token", "token_name": "agent" }), "{me}");

    let (err, org) = call(&app, TEST, t, "get_organization", json!({ "org": f.org })).await;
    assert!(!err, "{org}");
    assert_eq!(org["usage"]["plan"]["id"], "free");
    assert_eq!(org["usage"]["included_credits"], 25000);
    assert_eq!(org["usage"]["credits_this_month"], 0);

    let new_org = format!("{}-b", f.org);
    let (err, _) = call(&app, TEST, t, "create_organization", json!({ "slug": new_org, "name": "B" })).await;
    assert!(!err);
    let (err, p) =
        call(&app, TEST, t, "create_project", json!({ "org": new_org, "slug": "docs", "name": "Docs" })).await;
    assert!(!err, "{p}");
    let project = format!("{new_org}/docs");

    let (err, s) = call(&app, TEST, t, "update_project", json!({ "project": project, "dpi": 150 })).await;
    assert!(!err, "{s}");
    assert_eq!(s["settings"]["dpi"], 150);
    assert_eq!(s["settings"]["repository_url"], Value::Null);
    // Linking a repository needs the forge to agree; a URL VisualCI doesn't know is refused.
    let (err, s) = call(
        &app,
        TEST,
        t,
        "update_project",
        json!({ "project": project, "repository_url": "https://example.com/a/b" }),
    )
    .await;
    assert!(err && s.to_string().contains("isn't a repository URL"), "{s}");
    let (err, s) = call(&app, TEST, t, "update_project", json!({ "project": project, "dpi": 9000 })).await;
    assert!(err, "{s}");

    // Ignore rules for text snapshots: each scoped to a snapshot glob, checked when saved, blank lines dropped.
    let (err, s) = call(
        &app,
        TEST,
        t,
        "update_project",
        json!({ "project": project, "ignore_rules": [{ "snapshots": "api/**", "json_paths": ["$.generated_at", " "],
            "text_patterns": ["\\d{4}-\\d{2}-\\d{2}"] }] }),
    )
    .await;
    assert!(!err, "{s}");
    assert_eq!(s["settings"]["ignore_rules"][0]["snapshots"], "api/**");
    assert_eq!(s["settings"]["ignore_rules"][0]["json_paths"], json!(["$.generated_at"]));
    assert_eq!(s["settings"]["ignore_rules"][0]["text_patterns"], json!(["\\d{4}-\\d{2}-\\d{2}"]));
    for (rules, needle) in [
        (json!([{ "snapshots": "**", "json_paths": ["$.items["] }]), "JSON path"),
        (json!([{ "snapshots": "**", "text_patterns": ["("] }]), "pattern"),
        (json!([{ "snapshots": "", "json_paths": ["$.a"] }]), "names the snapshots"),
        (json!([{ "json_paths": ["$.a"] }]), "snapshots"),
    ] {
        let (err, s) =
            call(&app, TEST, t, "update_project", json!({ "project": project, "ignore_rules": rules })).await;
        assert!(err, "{s}");
        assert!(s.to_string().contains(needle), "{needle}: {s}");
    }

    let (err, token) =
        call(&app, TEST, t, "create_project_token", json!({ "project": project, "name": "CircleCI" })).await;
    assert!(!err, "{token}");
    assert!(token["token"].as_str().unwrap().starts_with("vci_"));
    let (_, got) = call(&app, TEST, t, "get_project", json!({ "project": project })).await;
    assert_eq!(got["tokens"].as_array().unwrap().len(), 1);
    let (err, _) =
        call(&app, TEST, t, "delete_project_token", json!({ "project": project, "token_id": token["id"] })).await;
    assert!(!err);

    // Someone else's organization stays invisible.
    let (err, _) = call(&app, TEST, t, "get_organization", json!({ "org": "nobody-else" })).await;
    assert!(err);
    Ok(())
}

#[laravel::test]
async fn projects_can_be_renamed(app: Application) -> laravel::Result<()> {
    const TEST: &str = "projects_can_be_renamed";
    let f = fixture().await?;
    let old = format!("{}/pdfs", f.org);
    let (err, s) =
        call(&app, TEST, &f.user_token, "update_project", json!({ "project": old, "slug": "monorepo" })).await;
    assert!(!err, "{s}");
    assert_eq!(s["settings"]["slug"], "monorepo");
    // The old reference is gone; the new one works.
    let (err, _) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": old })).await;
    assert!(err, "the old slug no longer finds the project");
    // Taken or invalid slugs are refused.
    let renamed = format!("{}/monorepo", f.org);
    let (err, got) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": renamed })).await;
    assert!(!err, "{got}");
    for (slug, needle) in [("shots", "already has"), ("Not OK", "lowercase")] {
        let (err, e) =
            call(&app, TEST, &f.user_token, "update_project", json!({ "project": renamed, "slug": slug })).await;
        assert!(err, "{e}");
        assert!(e.to_string().contains(needle), "{needle}: {e}");
    }
    Ok(())
}

/// A project token is CI's: it sends builds, reviews and comments, but can't mint tokens, change the project's settings
/// or see the organization's members, so a leaked CI secret can't keep itself alive or loosen the checks.
#[laravel::test]
async fn a_project_token_acts_as_a_member_not_an_admin(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_project_token_acts_as_a_member_not_an_admin";
    let f = fixture().await?;
    let t = &f.project_token;
    let (err, r) = call(&app, TEST, t, "create_project_token", json!({ "name": "spare" })).await;
    assert!(err, "no new tokens: {r}");
    let (err, r) = call(&app, TEST, t, "update_project", json!({ "ci_mode": "review" })).await;
    assert!(err, "no settings: {r}");
    let (err, org) = call(&app, TEST, t, "get_organization", json!({ "org": f.org })).await;
    assert!(!err, "{org}");
    assert_eq!(org["members"], json!([]), "no members' emails");
    assert_eq!(org["projects"].as_array().map(Vec::len), Some(1), "only its own project: {org}");
    let (_, orgs) = call(&app, TEST, t, "list_organizations", json!({})).await;
    assert_eq!(orgs["organizations"][0]["projects"], json!(["pdfs"]));
    // A person's token still can.
    let (err, r) = call(
        &app,
        TEST,
        &f.user_token,
        "create_project_token",
        json!({ "project": format!("{}/pdfs", f.org), "name": "spare" }),
    )
    .await;
    assert!(!err, "{r}");
    Ok(())
}

#[laravel::test]
async fn a_builds_visualci_yml_overrides_the_project_settings(app: Application) -> laravel::Result<()> {
    Box::pin(visualci_yml_overrides(app)).await
}

async fn visualci_yml_overrides(app: Application) -> laravel::Result<()> {
    use app::domain::build_settings::BuildSettings;
    use app::domain::snapshots::SnapshotParams;
    use app::models::{Build, Project};
    const TEST: &str = "a_builds_visualci_yml_overrides_the_project_settings";
    let f = fixture().await?;
    let t = &f.project_token;
    let pdfs = format!("{}/pdfs", f.org);
    // The project's own rules apply only to builds without `ignore` in their file.
    let (err, s) = call(
        &app,
        TEST,
        &f.user_token,
        "update_project",
        json!({ "project": pdfs, "ci_mode": "review", "ignore_rules": [{ "snapshots": "**", "json_paths": ["$.project_rule"] }] }),
    )
    .await;
    assert!(!err, "{s}");

    // A rule without a scope is refused, and so is the build.
    let (err, e) = call(
        &app,
        TEST,
        t,
        "create_build",
        json!({ "commit": "abc", "branch": "main", "config": { "ignore": [{ "json_paths": ["$.generated_at"] }] } }),
    )
    .await;
    assert!(err, "{e}");
    assert!(e.to_string().contains("visualci.yml"), "{e}");

    let config = json!({
        "ignore": [{ "snapshots": "api/**", "json_paths": ["$.generated_at"] }],
        "threshold": { "screenshots/**": 0.2 },
        "pdf": { "engine": "mutool", "dpi": 200 },
        "ci_mode": "strict",
    });
    let (err, build) =
        call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main", "config": config })).await;
    assert!(!err, "{build}");
    let (_, got) = call(&app, TEST, t, "get_build", json!({ "build": "1" })).await;
    assert_eq!(got["config"]["ci_mode"], "strict", "{got}");
    assert_eq!(got["ci_mode"], "strict", "{got}");

    let project = Project::find_or_fail(f.project_id).await?;
    let build = Build::query().filter(Build::project_id.eq(project.id) & Build::number.eq(1)).first().await?.unwrap();
    let text = |name: &str, ignore: Option<Value>| {
        serde_json::from_value::<SnapshotParams>(json!({
            "name": name, "kind": "text", "fingerprint": "c".repeat(64), "sha256": "d".repeat(64), "size": 2,
            "content_type": "application/json", "ignore": ignore,
        }))
        .unwrap()
    };
    let settings = BuildSettings::new(&project, &build).expect("the stored config validates");
    let mut regs = Vec::new();
    for p in [text("api/invoice", Some(json!({ "json_paths": ["$.in_test"] }))), text("other", None)] {
        p.validate().unwrap();
        regs.push(app::domain::snapshots::register(&build, &settings, "test", &p).await?.unwrap().snapshot);
    }
    let applied = |i: usize| serde_json::to_value(settings.applied_rules(&regs[i])).unwrap();
    assert_eq!(
        applied(0),
        json!([
            { "source": "file", "snapshots": "api/**", "json_paths": ["$.generated_at"], "text_patterns": [] },
            { "source": "test", "snapshots": null, "json_paths": ["$.in_test"], "text_patterns": [] },
        ])
    );
    // The file has `ignore`, so the project's rule doesn't apply, and its glob doesn't match `other`.
    assert_eq!(applied(1), json!([]));
    assert_eq!(settings.ci_mode(), "strict");
    assert_eq!(settings.renderer_key("x", None, "v1"), "mutool/200dpi/v1");
    assert_eq!(settings.renderer_key("x", Some("pdfbox"), "v1"), "pdfbox/200dpi/v1");
    let mut shot = regs[1].clone();
    shot.name = "screenshots/home".into();
    assert!((settings.diff_options(&shot).threshold - 0.2).abs() < 1e-9);
    assert!((settings.diff_options(&regs[1]).threshold - project.threshold).abs() < 1e-9);

    // An invalid rule in the test is refused.
    assert!(text("x", Some(json!({ "json_paths": ["$.a["] }))).validate().is_err());

    // Several rules each within the cap but over it together still all apply (each is parsed on its own).
    let many: Vec<String> = (0..150).map(|i| format!("$.k{i}")).collect();
    let (err, s) = call(
        &app,
        TEST,
        &f.user_token,
        "update_project",
        json!({ "project": pdfs, "ignore_rules": [{ "snapshots": "**", "json_paths": many }] }),
    )
    .await;
    assert!(!err, "{s}");

    // The file can tighten the CI mode but not loosen it.
    let (err, s) =
        call(&app, TEST, &f.user_token, "update_project", json!({ "project": pdfs, "ci_mode": "strict" })).await;
    assert!(!err, "{s}");
    let (err, loose) = call(
        &app,
        TEST,
        t,
        "create_build",
        json!({ "commit": "lmn", "branch": "main", "config": { "ci_mode": "review" } }),
    )
    .await;
    assert!(!err, "{loose}");
    let project = Project::find_or_fail(f.project_id).await?;
    let number = i32::try_from(loose["number"].as_i64().unwrap()).unwrap();
    let loose =
        Build::query().filter(Build::project_id.eq(project.id) & Build::number.eq(number)).first().await?.unwrap();
    assert_eq!(BuildSettings::new(&project, &loose).expect("the stored config validates").ci_mode(), "strict");
    assert!(loose.warnings.to_string().contains("only make the mode"), "{}", loose.warnings);

    // A file that hides more than its base's needs review; one that hides less doesn't.
    let make = |config: Value| {
        let mut b = loose.clone();
        b.config = Some(config);
        b
    };
    let base = make(json!({ "ignore": [{ "snapshots": "api/**", "json_paths": ["$.a"] }], "threshold": 0.1 }));
    let wider = make(json!({ "ignore": [{ "snapshots": "**", "json_paths": ["$.a"] }], "threshold": 0.1 }));
    let higher = make(json!({ "ignore": [{ "snapshots": "api/**", "json_paths": ["$.a"] }], "threshold": 0.3 }));
    let fewer = make(json!({ "ignore": [], "threshold": 0.05 }));
    let (b, w, h, l) = (
        BuildSettings::new(&project, &base).expect("the stored config validates"),
        BuildSettings::new(&project, &wider).expect("the stored config validates"),
        BuildSettings::new(&project, &higher).expect("the stored config validates"),
        BuildSettings::new(&project, &fewer).expect("the stored config validates"),
    );
    assert!(w.hides_more_than(&b));
    assert!(h.hides_more_than(&b));
    assert!(!l.hides_more_than(&b));
    assert!(!b.hides_more_than(&b));
    assert_eq!(b.unmatched_rules(["invoices/show"]).len(), 1);
    assert!(b.unmatched_rules(["api/invoices/show"]).is_empty());

    // A build without a file uses the project's settings.
    call(&app, TEST, t, "create_build", json!({ "commit": "def", "branch": "main" })).await;
    let plain = Build::query().filter(Build::project_id.eq(project.id) & Build::number.eq(3)).first().await?.unwrap();
    let settings = BuildSettings::new(&project, &plain).expect("the stored config validates");
    let other =
        app::domain::snapshots::register(&plain, &settings, "test", &text("other", None)).await?.unwrap().snapshot;
    assert_eq!(settings.ci_mode(), "strict");
    assert_eq!(serde_json::to_value(settings.applied_rules(&other)).unwrap()[0]["source"], "project");
    assert_eq!(settings.renderer_key("x", None, "v1"), format!("{}/{}dpi/v1", project.renderer, project.dpi));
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

/// The receive timeout is a project setting, 10 to 360 minutes (sc-8896).
#[laravel::test]
async fn the_receive_timeout_is_a_project_setting(app: Application) -> laravel::Result<()> {
    const TEST: &str = "the_receive_timeout_is_a_project_setting";
    let f = fixture().await?;
    let project = format!("{}/pdfs", f.org);
    let (err, s) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": project })).await;
    assert!(!err && s["settings"]["receive_timeout_minutes"] == 60, "60 by default: {s}");
    let (err, s) =
        call(&app, TEST, &f.user_token, "update_project", json!({ "project": project, "receive_timeout_minutes": 45 }))
            .await;
    assert!(!err && s["settings"]["receive_timeout_minutes"] == 45, "{s}");
    for minutes in [9, 361] {
        let (err, s) = call(
            &app,
            TEST,
            &f.user_token,
            "update_project",
            json!({ "project": project, "receive_timeout_minutes": minutes }),
        )
        .await;
        assert!(err, "{minutes}: {s}");
        assert!(s.as_str().unwrap_or_default().contains("receive_timeout_minutes must be 10 to 360 minutes"), "{s}");
    }
    let (_, s) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": project })).await;
    assert_eq!(s["settings"]["receive_timeout_minutes"], 45, "a refused change changes nothing");
    Ok(())
}

/// A pull request where nothing changed gets no comment by default; `comment_when_unchanged` turns that on.
#[laravel::test]
async fn comments_when_nothing_changed_are_off_until_turned_on(app: Application) -> laravel::Result<()> {
    const TEST: &str = "comments_when_nothing_changed_are_off_until_turned_on";
    let f = fixture().await?;
    let project = format!("{}/pdfs", f.org);
    let (err, s) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": project })).await;
    assert!(!err && s["settings"]["comment_when_unchanged"] == false, "off by default: {s}");
    let (err, s) = call(
        &app,
        TEST,
        &f.user_token,
        "update_project",
        json!({ "project": project, "comment_when_unchanged": true }),
    )
    .await;
    assert!(!err && s["settings"]["comment_when_unchanged"] == true, "{s}");
    Ok(())
}

/// Only an organization's admins invite people, with a person's token, and a recipient is invited at most three times
/// a day. (New: today's server has no golden for invite_member.)
#[laravel::test]
async fn invite_member_checks_who_may_invite_and_its_limits(app: Application) -> laravel::Result<()> {
    Box::pin(invite_member_checks(app)).await
}

async fn invite_member_checks(app: Application) -> laravel::Result<()> {
    const TEST: &str = "invite_member_checks_who_may_invite_and_its_limits";
    let f = fixture().await?;
    let org = Organization::find_or_fail(f.organization_id).await?;
    let member =
        create!(User { pid: laravel::str::uuid7(), name: "member", email: "member@example.com", staff: false }).await?;
    app::testing::fixtures::member(&org, &member, "member").await?;
    // Both memberships at one fixed time, so the golden never depends on a second ticking over between them and the
    // invitation (`since` has seconds).
    let org_id = org.id;
    db::query!("UPDATE memberships SET created_at = '2026-11-20 15:00:00+00' WHERE organization_id = {org_id}")
        .update()
        .await?;
    let member_token = token("user_tokens", member.id, "member", "vcu").await?;
    let invite = json!({ "org": f.org, "invitee": "ada@example.com", "role": "member" });

    let (err, r) = call(&app, TEST, &f.project_token, "invite_member", invite.clone()).await;
    assert!(err && r.to_string().contains("personal access token"), "a project token can't invite: {r}");
    let (err, r) = call(&app, TEST, &member_token, "invite_member", invite.clone()).await;
    assert!(err && r.to_string().contains("only an organization's admins"), "a member can't: {r}");

    let (err, r) = call(&app, TEST, &f.user_token, "invite_member", invite.clone()).await;
    assert!(!err, "{r}");
    assert_eq!(r["invitation"]["invitee"], "ada@example.com", "{r}");
    assert_eq!(r["invitation"]["role"], "member");
    // Inviting the same person again keeps one invitation (and one email). Someone invited three times in a day (here by
    // other organizations) isn't invited again until tomorrow.
    let (err, r) = call(&app, TEST, &f.user_token, "invite_member", invite.clone()).await;
    assert!(!err, "{r}");
    for n in 0..3 {
        let key = format!("invited:elsewhere:{n}");
        db::query!(
            "INSERT INTO emails (kind, dedupe_key, recipient, data) VALUES ('invited', {key}, 'bea@example.com', '{{}}')"
        )
        .insert()
        .await?;
    }
    let bea = json!({ "org": f.org, "invitee": "bea@example.com", "role": "read" });
    let (err, r) = call(&app, TEST, &f.user_token, "invite_member", bea).await;
    assert!(err && r.to_string().contains("invited too often"), "{r}");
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

/// A person's organizations, with their role, usage and projects. (New: today's tests read it with a project token
/// only.)
#[laravel::test]
async fn list_organizations_lists_a_persons_organizations(app: Application) -> laravel::Result<()> {
    const TEST: &str = "list_organizations_lists_a_persons_organizations";
    let f = fixture().await?;
    let (err, orgs) = call(&app, TEST, &f.user_token, "list_organizations", json!({})).await;
    assert!(!err, "{orgs}");
    assert_eq!(orgs["organizations"][0]["slug"], f.org);
    assert_eq!(orgs["organizations"][0]["role"], "admin");
    assert_eq!(orgs["organizations"][0]["projects"], json!(["pdfs", "shots"]));
    assert_eq!(orgs["organizations"][0]["usage"]["plan"]["id"], "free");
    Ok(())
}

/// A slug that's taken is refused in today's words. (New: today's server has no golden for it.)
#[laravel::test]
async fn create_organization_refuses_a_taken_slug(app: Application) -> laravel::Result<()> {
    const TEST: &str = "create_organization_refuses_a_taken_slug";
    let f = fixture().await?;
    let (err, r) =
        call(&app, TEST, &f.user_token, "create_organization", json!({ "slug": f.org, "name": "Again" })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!(format!("the slug {} is taken", f.org)));
    Ok(())
}

/// `update_organization` renames an organization with the settings page's rules: admins with a person's token, and the
/// old slug keeps working. (New: today's server has no such tool.)
#[laravel::test]
async fn admins_update_the_organization(app: Application) -> laravel::Result<()> {
    const TEST: &str = "admins_update_the_organization";
    let f = fixture().await?;
    let org = Organization::find_or_fail(f.organization_id).await?;
    let email = format!("{}@example.com", laravel::str::uuid7());
    let bob = create!(User { pid: laravel::str::uuid7(), name: "bob", email: email, staff: false }).await?;
    app::testing::fixtures::member(&org, &bob, "member").await?;
    // Both memberships at one fixed time, so the goldens never depend on a second ticking over between them (`since`
    // has seconds: main's CI failed on it at e0437f4).
    let org_id = org.id;
    db::query!("UPDATE memberships SET created_at = '2026-11-20 15:00:00+00' WHERE organization_id = {org_id}")
        .update()
        .await?;
    let bob_token = token("user_tokens", bob.id, "bob", "vcu").await?;
    let (t, new) = (&f.user_token, format!("{}-hq", f.org));

    let (err, r) = call(&app, TEST, &bob_token, "update_organization", json!({ "org": f.org, "slug": new })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!("only admins can change the organization's settings"));
    let (err, r) =
        call(&app, TEST, &f.project_token, "update_organization", json!({ "org": f.org, "name": "CI" })).await;
    assert!(err, "{r}");
    assert!(r.as_str().unwrap_or("").contains("personal access token"), "{r}");
    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "slug": "Bad Slug" })).await;
    assert!(err, "{r}");
    assert!(r.as_str().unwrap_or("").starts_with("slugs use lowercase letters"), "{r}");
    let other = format!("{}-other", f.org);
    create!(Organization { pid: laravel::str::uuid7(), slug: other.clone(), name: "Other" }).await?;
    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "slug": other })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!("that slug is taken"));

    // Another organization's old slug stays its own
    let other_org = Organization::by_slug(&other).await?.expect("the other organization");
    let renamed = format!("{other}-2");
    other_org.rename_slug(&renamed).await?.expect("renamed");
    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "slug": other })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!("that slug is taken"));
    // Someone outside isn't told it exists
    let email = format!("{}@example.com", laravel::str::uuid7());
    let eve = create!(User { pid: laravel::str::uuid7(), name: "eve", email: email, staff: false }).await?;
    let eve_token = token("user_tokens", eve.id, "eve", "vcu").await?;
    let (err, r) = call(&app, TEST, &eve_token, "update_organization", json!({ "org": f.org, "name": "Eve's" })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!(format!("no organization {} that this token can see", f.org)));

    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "name": "Renamed" })).await;
    assert!(!err, "{r}");
    assert_eq!((r["name"].as_str(), r["slug"].as_str()), (Some("Renamed"), Some(f.org.as_str())));
    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "slug": new })).await;
    assert!(!err, "{r}");
    assert_eq!(r["slug"], json!(new));
    assert_eq!(r["projects"][0]["project"], json!(format!("{new}/pdfs")));
    // The old slug still names it, and its project
    let (err, r) = call(&app, TEST, t, "get_organization", json!({ "org": f.org })).await;
    assert!(!err, "{r}");
    assert_eq!(r["slug"], json!(new));
    let (err, r) = call(&app, TEST, t, "get_project", json!({ "project": format!("{}/pdfs", f.org) })).await;
    assert!(!err, "{r}");
    assert_eq!(r["project"], json!(format!("{new}/pdfs")));
    Ok(())
}

/// A GitHub App key made once per run (base64 of its PEM).
fn app_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        use rsa::{Generate, pkcs1::EncodeRsaPrivateKey};
        let key = rsa::PrivateKey::generate();
        let pem = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("its PEM");
        base64::engine::general_purpose::STANDARD.encode(pem.as_bytes())
    })
}

/// The GitHub App set up.
fn forges() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_GITHUB_APP_ID", "1")
        .with_env("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key())
        .create()
}

/// update_project links the repository when the person maintains it on GitHub, refuses a writer in today's words, and
/// a project token never links. (New files: today's tests link with a GitHub stub server, not over MCP.)
#[laravel::test(app = forges)]
async fn update_project_links_a_repository_as_the_forge_allows(app: Application) -> laravel::Result<()> {
    Box::pin(mcp_links(app)).await
}

async fn mcp_links(app: Application) -> laravel::Result<()> {
    use laravel::http::client;
    const TEST: &str = "update_project_links_a_repository_as_the_forge_allows";
    let f = fixture().await?;
    let oid = f.organization_id;
    let owner: i64 =
        db::query!("SELECT user_id FROM memberships WHERE organization_id = {oid}").scalar().await?.unwrap();
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({owner}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let github = |role: &str| {
        client::fake()
            .with("api.github.com/repos/acme/web/installation", json!({ "id": 7 }))
            .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
            .with("api.github.com/user/1001", json!({ "id": 1001, "login": "ada" }))
            .with("api.github.com/repos/acme/web/collaborators/ada", client::response().status(204))
            .with("api.github.com/repos/acme/web/collaborators/ada/permission", json!({ "role_name": role }))
            .with(
                "api.github.com/repositories/42",
                json!({ "id": 42, "full_name": "acme/web", "private": false, "license": { "spdx_id": "MIT" } }),
            )
            .with(
                "api.github.com/repos/acme/web",
                json!({ "id": 42, "private": false, "license": { "spdx_id": "MIT" } }),
            )
    };
    let pdfs = format!("{}/pdfs", f.org);
    let link = json!({ "project": pdfs, "repository_url": "https://github.com/acme/web" });

    let (err, r) = call(&app, TEST, &f.project_token, "update_project", link.clone()).await;
    assert!(err && r.to_string().contains("only an admin"), "a project token never links: {r}");
    {
        let _github = github("write");
        let (err, r) = call(&app, TEST, &f.user_token, "update_project", link.clone()).await;
        assert!(err && r.to_string().contains("can link it (you're write)"), "{r}");
    }
    let _github = github("maintain");
    let (err, r) = call(&app, TEST, &f.user_token, "update_project", link).await;
    assert!(!err, "{r}");
    assert_eq!(r["settings"]["repository_url"], "https://github.com/acme/web", "{r}");
    assert_eq!(r["settings"]["forge_app_installed"], true);
    Ok(())
}

/// `delete_project`: an admin with their own token deletes a project, typing its full `org/project` name; a project
/// token and a member are refused, and so is a wrong name. Afterwards the project answers like one that isn't there.
#[laravel::test]
async fn delete_project_takes_an_admin_and_the_projects_full_name(app: Application) -> laravel::Result<()> {
    const TEST: &str = "delete_project_takes_an_admin_and_the_projects_full_name";
    let f = fixture().await?;
    let pdfs = format!("{}/pdfs", f.org);
    let project_id = f.project_id;

    let (err, r) =
        call(&app, TEST, &f.project_token, "delete_project", json!({ "project": pdfs, "confirm": pdfs })).await;
    assert!(err, "a project token never deletes: {r}");

    let email = format!("{}@example.com", laravel::str::uuid7());
    let member = create!(User { pid: laravel::str::uuid7(), name: "member", email: email, staff: false }).await?;
    let org = Organization::find_or_fail(f.organization_id).await?;
    app::testing::fixtures::member(&org, &member, "member").await?;
    let member_token = token("user_tokens", member.id, "agent", "vcu").await?;
    let (err, r) = call(&app, TEST, &member_token, "delete_project", json!({ "project": pdfs, "confirm": pdfs })).await;
    assert!(err, "a member never deletes: {r}");

    let (err, r) =
        call(&app, TEST, &f.user_token, "delete_project", json!({ "project": pdfs, "confirm": "pdfs" })).await;
    assert!(err, "the bare slug isn't the full name: {r}");

    let live: Option<i64> =
        db::query!("SELECT id FROM projects WHERE id = {project_id} AND deleted_at IS NULL").scalar().await?;
    assert!(live.is_some(), "refused calls leave the project alone");

    let (err, r) = call(&app, TEST, &f.user_token, "delete_project", json!({ "project": pdfs, "confirm": pdfs })).await;
    assert!(!err, "{r}");
    assert_eq!(r["deleted"], pdfs);
    assert_eq!(r["purge_after_days"], 7);
    let deleted_by: Option<i64> =
        db::query!("SELECT deleted_by FROM projects WHERE id = {project_id}").scalar().await?;
    assert!(deleted_by.is_some(), "soft-deleted by the admin, as the web app does");

    let (err, r) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": pdfs })).await;
    assert!(err, "gone at once: {r}");
    // Its project token stops authenticating at all.
    app.post("/mcp")
        .header("authorization", format!("Bearer {}", f.project_token))
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .header("accept", "application/json, text/event-stream")
        .await
        .assert_status(401);
    Ok(())
}

/// After the organization's slug changes, a project token still answers to its project's old name (resolved to the
/// same organization by id), and still refuses another organization's project.
#[laravel::test]
async fn a_project_token_answers_to_its_projects_old_name(app: Application) -> laravel::Result<()> {
    let f = fixture().await?;
    let new = format!("{}-hq", f.org);
    app::auth::orgs::rename(f.organization_id, &new).await?;
    let get = |project: String| {
        app.post("/mcp")
            .header("authorization", format!("Bearer {}", f.project_token))
            .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "get_project", "arguments": { "project": project } } }))
            .header("accept", "application/json, text/event-stream")
    };
    for name in [format!("{}/pdfs", f.org), format!("{new}/pdfs")] {
        let r = get(name.clone()).await;
        r.assert_ok();
        assert_eq!(r.json()["result"]["isError"].as_bool(), Some(false), "{name}: {}", r.text());
    }
    let r = get(format!("{}/shots", f.org)).await;
    assert_eq!(r.json()["result"]["isError"].as_bool(), Some(true), "{}", r.text());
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
