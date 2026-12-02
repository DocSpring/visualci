//! The MCP server's build, snapshot, review, comment, skill and feedback tools: today's answers (tests/golden/mcp) for
//! the same calls. The organization, project and token tools (and `whoami`) come with subdomains' organizations
//! (#70); their calls in these tests are added with them.

mod golden;

use std::collections::HashMap;
use std::sync::Mutex;

use app::models::{Feedback, Organization, User};
use base64::Engine;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

struct Fixture {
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
    let email = format!("{}@example.com", laravel::str::uuid7().simple());
    let user = create!(User { pid: laravel::str::uuid7(), name: "owner", email: email, staff: false }).await?;
    let slug = format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..]);
    let org = create!(Organization { pid: laravel::str::uuid7(), slug: slug, name: "Org" }).await?;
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
    Ok(Fixture {
        organization_id: org.id,
        project_id: project.id,
        user_token: token("user_tokens", user.id, "agent", "vcu").await?,
        project_token: token("project_tokens", project.id, "ci", "vci").await?,
    })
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

/// A file the blob store already has, so registering it stores nothing and the test needs no store.
async fn stored(text: &str) -> laravel::Result<()> {
    let sha = visualci_core::sha256_hex(text.as_bytes());
    let size = i64::try_from(text.len()).unwrap_or_default();
    db::query!(
        "INSERT INTO blobs (sha256, size, content_type, uploaded_at) VALUES ({sha}, {size}, 'text/plain', now())"
    )
    .insert()
    .await?;
    Ok(())
}

#[laravel::test]
async fn rejects_requests_without_a_valid_token(app: Application) -> laravel::Result<()> {
    app.post("/mcp")
        .header("authorization", "Bearer vcu_wrong")
        .header("accept", "application/json, text/event-stream")
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .await
        .assert_status(401);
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

    // One text snapshot was sent and nothing was drawn or diffed: one snapshot check, one credit. (Today's test reads
    // it from get_organization, which comes with the organization tools.)
    let (_, build) = call(&app, TEST, t, "get_build", json!({ "build": "1" })).await;
    assert_eq!(build["state"], "completed", "{build}");
    assert_eq!(app::domain::credits::used_this_month(f.organization_id).await?, 1);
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
    let settings = BuildSettings::new(&project, &build);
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
    // Today's test also reads the thread from whoami, which comes with the organization tools.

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
