//! The MCP server: personal access tokens reach everything their user can, project tokens only their project.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::{
    app::App,
    models::{_entities::users, organizations, project_tokens, projects, user_tokens},
};

struct Fixture {
    org: String,
    user_token: String,
    project_token: String,
    other_project_token: String,
}

async fn fixture(ctx: &loco_rs::prelude::AppContext) -> Fixture {
    use loco_rs::prelude::*;
    let user = users::ActiveModel {
        pid: Set(Uuid::new_v4()),
        email: Set(format!("{}@example.com", Uuid::new_v4())),
        password: Set(String::new()),
        api_key: Set(format!("lo-{}", Uuid::new_v4())),
        name: Set("owner".to_string()),
        ..Default::default()
    }
    .insert(&ctx.db)
    .await
    .unwrap();
    let slug = format!("org-{}", &Uuid::new_v4().to_string()[..8]);
    let org = organizations::Model::create_with_admin(&ctx.db, &slug, "Org", user.id).await.unwrap();
    let project = projects::Model::create(&ctx.db, org.id, "pdfs", "PDFs").await.unwrap();
    let other = projects::Model::create(&ctx.db, org.id, "shots", "Screenshots").await.unwrap();
    Fixture {
        org: slug,
        user_token: user_tokens::Model::generate(&ctx.db, user.id, "agent").await.unwrap().1,
        project_token: project_tokens::Model::generate(&ctx.db, project.id, "ci").await.unwrap().1,
        other_project_token: project_tokens::Model::generate(&ctx.db, other.id, "ci").await.unwrap().1,
    }
}

/// Calls a tool and returns (is_error, structured content or the first text block).
async fn call(
    request: &axum_test::TestServer,
    token: &str,
    tool: &str,
    args: serde_json::Value,
) -> (bool, serde_json::Value) {
    let response = request
        .post("/mcp")
        .add_header("authorization", format!("Bearer {token}"))
        .add_header("accept", "application/json, text/event-stream")
        .json(&serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": tool, "arguments": args },
        }))
        .await;
    assert_eq!(response.status_code(), 200, "{tool}: {}", response.text());
    let body: serde_json::Value = response.json();
    let result = &body["result"];
    assert!(result.is_object(), "{tool}: {body}");
    super::json_snapshots::record("mcp", tool, &serde_json::json!({ "arguments": args, "result": result }));
    let is_error = result["isError"].as_bool().unwrap_or(false);
    let value = if result["structuredContent"].is_null() {
        serde_json::json!(result["content"][0]["text"])
    } else {
        result["structuredContent"].clone()
    };
    (is_error, value)
}

#[tokio::test]
#[serial]
async fn rejects_requests_without_a_valid_token() {
    request::<App, _, _>(|request, _ctx| async move {
        let response = request
            .post("/mcp")
            .add_header("authorization", "Bearer vcu_wrong")
            .add_header("accept", "application/json, text/event-stream")
            .json(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .await;
        assert_eq!(response.status_code(), 401);
    })
    .await;
}

/// What an agent sees first: every tool, its description and input schema, for each kind of token.
/// What directories and strict clients need from a tool schema: no `$ref`, `$defs`, `oneOf` or `anyOf` anywhere, and
/// a `type` on every property, nested ones too.
pub fn check_schema(path: &str, schema: &serde_json::Value) {
    for key in ["$ref", "$defs", "definitions", "oneOf", "anyOf"] {
        assert!(schema.get(key).is_none(), "{path} has {key}: {schema}");
    }
    for (name, property) in schema["properties"].as_object().into_iter().flatten() {
        assert!(property.is_object(), "{path}.{name} is {property}");
        assert!(property.get("type").is_some(), "{path}.{name} has no type: {property}");
        check_schema(&format!("{path}.{name}"), property);
    }
    if let Some(items) = schema.get("items") {
        assert!(items.get("type").is_some(), "{path}[] has no type: {items}");
        check_schema(&format!("{path}[]"), items);
    }
}

#[tokio::test]
#[serial]
async fn lists_the_tools_each_kind_of_token_can_use() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        for (kind, token) in [("user", &f.user_token), ("project", &f.project_token)] {
            let response = request
                .post("/mcp")
                .add_header("authorization", format!("Bearer {token}"))
                .add_header("accept", "application/json, text/event-stream")
                .json(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
                .await;
            assert_eq!(response.status_code(), 200, "{}", response.text());
            let body: serde_json::Value = response.json();
            let tools = body["result"]["tools"].as_array().expect("a tools list");
            assert!(!tools.is_empty());
            // What the MCP TypeScript SDK checks (Executor and other clients built on it refuse the whole list
            // otherwise): each schema is an object of type object, and every property's schema is an object.
            for tool in tools {
                for key in ["inputSchema", "outputSchema"] {
                    let Some(schema) = tool.get(key) else { continue };
                    assert_eq!(schema["type"], "object", "{} {key}", tool["name"]);
                    check_schema(&format!("{} {key}", tool["name"]), schema);
                }
            }
            super::json_snapshots::record("mcp", &format!("tools-list-{kind}-token"), &body["result"]);
        }
    })
    .await;
}

/// Every tool refuses an argument it doesn't take, naming it and listing what it does take, instead of ignoring it:
/// an ignored `comment` on `review` once dropped agents' approval notes without a word (sc-8771).
#[tokio::test]
#[serial]
async fn every_tool_refuses_arguments_it_does_not_take() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let response = request
            .post("/mcp")
            .add_header("authorization", format!("Bearer {}", f.user_token))
            .add_header("accept", "application/json, text/event-stream")
            .json(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
            .await;
        let body: serde_json::Value = response.json();
        let tools = body["result"]["tools"].as_array().expect("a tools list").clone();
        for tool in &tools {
            let name = tool["name"].as_str().unwrap();
            assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{name} says it takes nothing else");
            let response = request
                .post("/mcp")
                .add_header("authorization", format!("Bearer {}", f.user_token))
                .add_header("accept", "application/json, text/event-stream")
                .json(&serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": name, "arguments": { "not_an_argument": 1 } },
                }))
                .await;
            let result = &response.json::<serde_json::Value>()["result"];
            assert_eq!(result["isError"], true, "{name}: {result}");
            let text = result["content"][0]["text"].as_str().unwrap_or_default();
            assert!(text.starts_with(&format!("{name} doesn't take `not_an_argument`.")), "{name}: {text}");
            assert!(text.contains(&format!("{name} takes:")) && text.contains("Example:"), "{name}: {text}");
        }
        // A misspelt argument: refused, naming it, never silently dropped.
        let (err, text) = call(
            &request,
            &f.user_token,
            "review",
            serde_json::json!({ "build": 1, "action": "approve", "notes": "x" }),
        )
        .await;
        assert!(err && text.as_str().unwrap().contains("doesn't take `notes`"), "{text}");
    })
    .await;
}

/// Numbers sent as strings are read as numbers ("2" for an integer argument), so an agent with an older copy of a
/// tool's schema doesn't have to try again; a string that isn't a number still gets the error naming the argument
/// (sc-8845).
#[tokio::test]
#[serial]
async fn numbers_sent_as_strings_are_read_as_numbers() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let t = &f.project_token;
        let (err, r) = call(&request, t, "list_builds", serde_json::json!({ "limit": "2" })).await;
        assert!(!err, "{r}");
        let (err, r) = call(&request, t, "list_builds", serde_json::json!({ "limit": "lots" })).await;
        assert!(err && r.as_str().unwrap().contains("list_builds takes:"), "{r}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_personal_token_manages_organizations_projects_and_tokens() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let t = &f.user_token;

        let (err, me) = call(&request, t, "whoami", serde_json::json!({})).await;
        assert!(!err);
        assert_eq!(me["kind"], "user");
        assert_eq!(me["organizations"][0]["projects"].as_array().unwrap().len(), 2);

        let (err, org) = call(&request, t, "get_organization", serde_json::json!({ "org": f.org })).await;
        assert!(!err, "{org}");
        assert_eq!(org["usage"]["plan"]["id"], "free");
        assert_eq!(org["usage"]["included_credits"], 25000);
        assert_eq!(org["usage"]["credits_this_month"], 0);

        let new_org = format!("{}-b", f.org);
        let (err, _) = call(&request, t, "create_organization", serde_json::json!({ "slug": new_org, "name": "B" })).await;
        assert!(!err);
        let (err, p) =
            call(&request, t, "create_project", serde_json::json!({ "org": new_org, "slug": "docs", "name": "Docs" })).await;
        assert!(!err, "{p}");
        let project = format!("{new_org}/docs");

        let (err, s) = call(
            &request,
            t,
            "update_project",
            serde_json::json!({ "project": project, "dpi": 150 }),
        )
        .await;
        assert!(!err, "{s}");
        assert_eq!(s["settings"]["dpi"], 150);
        assert_eq!(s["settings"]["repository_url"], serde_json::Value::Null);
        // Linking a repository needs the forge to agree; a URL VisualCI doesn't know is refused.
        let (err, s) = call(
            &request,
            t,
            "update_project",
            serde_json::json!({ "project": project, "repository_url": "https://example.com/a/b" }),
        )
        .await;
        assert!(err && s.to_string().contains("isn't a repository URL"), "{s}");
        let (err, s) = call(&request, t, "update_project", serde_json::json!({ "project": project, "dpi": 9000 })).await;
        assert!(err, "{s}");

        // Ignore rules for text snapshots: each scoped to a snapshot glob, checked when saved, blank lines dropped.
        let (err, s) = call(
            &request,
            t,
            "update_project",
            serde_json::json!({ "project": project, "ignore_rules": [{ "snapshots": "api/**", "json_paths": ["$.generated_at", " "], "text_patterns": ["\\d{4}-\\d{2}-\\d{2}"] }] }),
        )
        .await;
        assert!(!err, "{s}");
        assert_eq!(s["settings"]["ignore_rules"][0]["snapshots"], "api/**");
        assert_eq!(s["settings"]["ignore_rules"][0]["json_paths"], serde_json::json!(["$.generated_at"]));
        assert_eq!(s["settings"]["ignore_rules"][0]["text_patterns"], serde_json::json!(["\\d{4}-\\d{2}-\\d{2}"]));
        for (rules, needle) in [
            (serde_json::json!([{ "snapshots": "**", "json_paths": ["$.items["] }]), "JSON path"),
            (serde_json::json!([{ "snapshots": "**", "text_patterns": ["("] }]), "pattern"),
            (serde_json::json!([{ "snapshots": "", "json_paths": ["$.a"] }]), "names the snapshots"),
            (serde_json::json!([{ "json_paths": ["$.a"] }]), "snapshots"),
        ] {
            let (err, s) =
                call(&request, t, "update_project", serde_json::json!({ "project": project, "ignore_rules": rules }))
                    .await;
            assert!(err, "{s}");
            assert!(s.to_string().contains(needle), "{needle}: {s}");
        }

        let (err, token) =
            call(&request, t, "create_project_token", serde_json::json!({ "project": project, "name": "CircleCI" })).await;
        assert!(!err);
        assert!(token["token"].as_str().unwrap().starts_with("vci_"));
        let (_, got) = call(&request, t, "get_project", serde_json::json!({ "project": project })).await;
        assert_eq!(got["tokens"].as_array().unwrap().len(), 1);
        let (err, _) = call(
            &request,
            t,
            "delete_project_token",
            serde_json::json!({ "project": project, "token_id": token["id"] }),
        )
        .await;
        assert!(!err);

        // Someone else's organization stays invisible.
        let (err, _) = call(&request, t, "get_organization", serde_json::json!({ "org": "nobody-else" })).await;
        assert!(err);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn projects_can_be_renamed() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let old = format!("{}/pdfs", f.org);
        let (err, s) =
            call(&request, &f.user_token, "update_project", serde_json::json!({ "project": old, "slug": "monorepo" }))
                .await;
        assert!(!err, "{s}");
        assert_eq!(s["settings"]["slug"], "monorepo");
        // The old reference is gone; the new one works.
        let (err, _) = call(&request, &f.user_token, "get_project", serde_json::json!({ "project": old })).await;
        assert!(err, "the old slug no longer finds the project");
        // Taken or invalid slugs are refused.
        let renamed = format!("{}/monorepo", f.org);
        let (err, got) = call(&request, &f.user_token, "get_project", serde_json::json!({ "project": renamed })).await;
        assert!(!err, "{got}");
        for (slug, needle) in [("shots", "already has"), ("Not OK", "lowercase")] {
            let (err, e) = call(
                &request,
                &f.user_token,
                "update_project",
                serde_json::json!({ "project": renamed, "slug": slug }),
            )
            .await;
            assert!(err, "{e}");
            assert!(e.to_string().contains(needle), "{needle}: {e}");
        }
        assert_eq!(visualci_server::workers::forge_check::check_name("default"), "VisualCI");
        assert_eq!(visualci_server::workers::forge_check::check_name("pdf"), "VisualCI: pdf");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_project_token_reaches_only_its_project() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let (err, builds) = call(&request, &f.project_token, "list_builds", serde_json::json!({})).await;
        assert!(!err, "{builds}");
        let other = format!("{}/shots", f.org);
        let (err, msg) = call(&request, &f.project_token, "list_builds", serde_json::json!({ "project": other })).await;
        assert!(err, "{msg}");
        let (err, _) =
            call(&request, &f.project_token, "create_organization", serde_json::json!({ "slug": "x-y", "name": "X" }))
                .await;
        assert!(err);
        let (err, _) = call(&request, &f.other_project_token, "get_project", serde_json::json!({})).await;
        assert!(!err);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn runs_a_build_from_uploaded_files() {
    request::<App, _, _>(|request, ctx| async move {
        use base64::Engine;
        let f = fixture(&ctx).await;
        let t = &f.project_token;
        let (err, build) =
            call(&request, t, "create_build", serde_json::json!({ "commit": "abc", "branch": "main" })).await;
        assert!(!err, "{build}");
        assert_eq!(build["state"], "receiving");
        // Stored already, so the test needs no blob store (CI has none): registration finds it and stores nothing.
        let text = "hello\nworld\n";
        {
            use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
            let sha = visualci_core::sha256_hex(text.as_bytes());
            let blob = visualci_server::models::blobs::Model::register(&ctx.db, &sha, 12, "text/plain").await.unwrap();
            let mut active = blob.into_active_model();
            active.uploaded_at = Set(Some(chrono::Utc::now().into()));
            active.update(&ctx.db).await.unwrap();
        }
        let content = base64::engine::general_purpose::STANDARD.encode(text);
        let (err, up) = call(
            &request,
            t,
            "upload_snapshots",
            serde_json::json!({ "build": 1, "files": [{ "name": "greeting", "content_base64": content, "filename": "greeting.txt" }] }),
        )
        .await;
        assert!(!err, "{up}");
        assert_eq!(up["snapshots"][0]["name"], "greeting");
        assert_eq!(up["snapshots"][0]["stored"], false);
        let (err, bad) = call(
            &request,
            t,
            "upload_snapshots",
            serde_json::json!({ "build": "1", "files": [{ "name": "x", "content_base64": "%%%" }] }),
        )
        .await;
        assert!(err, "{bad}");
        let (err, done) = call(&request, t, "finalize_build", serde_json::json!({ "build": "#1" })).await;
        assert!(!err, "{done}");
        assert_ne!(done["state"], "receiving");

        // One text snapshot was sent and nothing was drawn or diffed: one snapshot check, one credit.
        let (_, build) = call(&request, t, "get_build", serde_json::json!({ "build": "1" })).await;
        if build["state"] == "completed" {
            // The usage history is the organization's people's to see (it names every project's builds).
            let (_, org) =
                call(&request, &f.user_token, "get_organization", serde_json::json!({ "org": f.org })).await;
            assert_eq!(org["usage"]["credits_this_month"], 1, "{org}");
            assert_eq!(org["usage_history"][0]["credits"], 1, "{org}");
        }
    })
    .await;
}

/// Agents send a build as a number, a numeric string, "#N" or the build's id; every tool that takes a build reads
/// all four, and an argument it can't read gets the tool's real fields and an example call.
#[tokio::test]
#[serial]
async fn tools_that_take_a_build_read_every_form_and_explain_bad_arguments() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let t = &f.project_token;
        let (err, build) =
            call(&request, t, "create_build", serde_json::json!({ "commit": "abc", "branch": "main" })).await;
        assert!(!err, "{build}");
        let id = build["id"].as_str().unwrap().to_string();
        let forms = [serde_json::json!(1), serde_json::json!("1"), serde_json::json!("#1"), serde_json::json!(id)];
        for build in &forms {
            let calls = [
                ("get_build", serde_json::json!({ "build": build })),
                ("get_snapshot", serde_json::json!({ "build": build, "name": "missing" })),
                ("review", serde_json::json!({ "build": build, "action": "approve" })),
                (
                    "review_page",
                    serde_json::json!({ "build": build, "name": "missing", "position": 1, "action": "variant" }),
                ),
            ];
            for (tool, args) in calls {
                let (_, answer) = call(&request, t, tool, args).await;
                assert!(!answer.to_string().contains("no build"), "{tool} {build}: {answer}");
                assert!(!answer.to_string().contains("failed to deserialize"), "{tool} {build}: {answer}");
            }
        }
        let (err, done) =
            call(&request, t, "finalize_build", serde_json::json!({ "build": id, "allow_empty": true })).await;
        assert!(!err, "{done}");

        let (err, unknown) = call(&request, t, "get_snapshot", serde_json::json!({ "build_number": 1 })).await;
        assert!(err && unknown.as_str().unwrap().starts_with("get_snapshot doesn't take `build_number`."), "{unknown}");
        let (err, missing) = call(&request, t, "get_snapshot", serde_json::json!({})).await;
        assert!(err, "{missing}");
        let text = missing.as_str().unwrap();
        assert!(text.contains("missing field `build`"), "{text}");
        assert!(text.contains("get_snapshot takes:"), "{text}");
        assert!(text.contains("- build (required; integer or string)"), "{text}");
        assert!(text.contains("- id (string): The snapshot's id"), "{text}");
        assert!(text.contains(r#"Example: {"build":8}"#), "{text}");
        let (err, wrong) = call(&request, t, "review", serde_json::json!({ "build": true, "action": "approve" })).await;
        let text = wrong.as_str().unwrap();
        assert!(err && text.contains("review takes:\n- action (required; string)"), "{text}");
        assert!(text.contains(r#"Example: {"action":"<action>","build":8}"#), "{text}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_builds_visualci_yml_overrides_the_project_settings() {
    request::<App, _, _>(|request, ctx| async move {
        use visualci_server::models::{builds, snapshots};
        let f = fixture(&ctx).await;
        let t = &f.project_token;
        // The project's own rules apply only to builds without `ignore` in their file.
        let (err, s) = call(
            &request,
            &f.user_token,
            "update_project",
            serde_json::json!({ "project": format!("{}/pdfs", f.org), "ci_mode": "review",
                "ignore_rules": [{ "snapshots": "**", "json_paths": ["$.project_rule"] }] }),
        )
        .await;
        assert!(!err, "{s}");

        // A rule without a scope is refused, and so is the build.
        let (err, e) = call(
            &request,
            t,
            "create_build",
            serde_json::json!({ "commit": "abc", "branch": "main",
                "config": { "ignore": [{ "json_paths": ["$.generated_at"] }] } }),
        )
        .await;
        assert!(err, "{e}");
        assert!(e.to_string().contains("visualci.yml"), "{e}");

        let config = serde_json::json!({
            "ignore": [{ "snapshots": "api/**", "json_paths": ["$.generated_at"] }],
            "threshold": { "screenshots/**": 0.2 },
            "pdf": { "engine": "mutool", "dpi": 200 },
            "ci_mode": "strict",
        });
        let (err, build) = call(
            &request,
            t,
            "create_build",
            serde_json::json!({ "commit": "abc", "branch": "main", "config": config }),
        )
        .await;
        assert!(!err, "{build}");
        let (_, got) = call(&request, t, "get_build", serde_json::json!({ "build": "1" })).await;
        assert_eq!(got["config"]["ci_mode"], "strict", "{got}");
        assert_eq!(got["ci_mode"], "strict", "{got}");

        let build = builds::Model::find_by_number(
            &ctx.db,
            projects::Model::find_by_slugs(&ctx.db, &f.org, "pdfs").await.unwrap().id,
            1,
        )
        .await
        .unwrap();
        let project = projects::Model::find_by_id(&ctx.db, build.project_id).await.unwrap();
        let text = |name: &str, ignore: Option<serde_json::Value>| {
            serde_json::from_value::<snapshots::SnapshotParams>(serde_json::json!({
                "name": name, "kind": "text", "fingerprint": "c".repeat(64), "sha256": "d".repeat(64), "size": 2,
                "content_type": "application/json", "ignore": ignore,
            }))
            .unwrap()
        };
        let regs = build
            .register_snapshots(
                &ctx.db,
                &project,
                "test",
                &[text("api/invoice", Some(serde_json::json!({ "json_paths": ["$.in_test"] }))), text("other", None)],
            )
            .await
            .unwrap();
        let settings = build.settings(&project);
        let applied = |i: usize| serde_json::to_value(settings.applied_rules(&regs[i].snapshot)).unwrap();
        assert_eq!(
            applied(0),
            serde_json::json!([
                { "source": "file", "snapshots": "api/**", "json_paths": ["$.generated_at"], "text_patterns": [] },
                { "source": "test", "snapshots": null, "json_paths": ["$.in_test"], "text_patterns": [] },
            ])
        );
        // The file has `ignore`, so the project's rule doesn't apply, and its glob doesn't match `other`.
        assert_eq!(applied(1), serde_json::json!([]));
        assert_eq!(settings.ci_mode(), "strict");
        assert_eq!(settings.renderer_key(None, "v1"), "mutool/200dpi/v1");
        assert_eq!(settings.renderer_key(Some("pdfbox"), "v1"), "pdfbox/200dpi/v1");
        let mut shot = regs[1].snapshot.clone();
        shot.name = "screenshots/home".into();
        assert!((settings.diff_options(&shot).threshold - 0.2).abs() < 1e-9);
        assert!((settings.diff_options(&regs[1].snapshot).threshold - project.threshold).abs() < 1e-9);

        // An invalid rule in the test is refused.
        let bad = build
            .register_snapshots(
                &ctx.db,
                &project,
                "test",
                &[text("x", Some(serde_json::json!({ "json_paths": ["$.a["] })))],
            )
            .await;
        assert!(bad.is_err());

        // Several rules each within the cap but over it together still all apply (each is parsed on its own).
        let many: Vec<String> = (0..150).map(|i| format!("$.k{i}")).collect();
        let (err, s) = call(
            &request,
            &f.user_token,
            "update_project",
            serde_json::json!({ "project": format!("{}/pdfs", f.org),
                "ignore_rules": [{ "snapshots": "**", "json_paths": many }] }),
        )
        .await;
        assert!(!err, "{s}");

        // The file can tighten the CI mode but not loosen it.
        let (err, s) = call(
            &request,
            &f.user_token,
            "update_project",
            serde_json::json!({ "project": format!("{}/pdfs", f.org), "ci_mode": "strict" }),
        )
        .await;
        assert!(!err, "{s}");
        let (err, loose) = call(
            &request,
            t,
            "create_build",
            serde_json::json!({ "commit": "lmn", "branch": "main", "config": { "ci_mode": "review" } }),
        )
        .await;
        assert!(!err, "{loose}");
        let project = projects::Model::find_by_id(&ctx.db, build.project_id).await.unwrap();
        let loose =
            builds::Model::find_by_number(&ctx.db, project.id, loose["number"].as_i64().unwrap() as i32).await.unwrap();
        assert_eq!(loose.settings(&project).ci_mode(), "strict");
        assert!(loose.warnings.to_string().contains("only make the mode"), "{}", loose.warnings);

        // A file that hides more than its base's needs review; one that hides less doesn't.
        let make = |config: serde_json::Value| {
            let mut b = loose.clone();
            b.config = Some(config);
            b
        };
        let base =
            make(serde_json::json!({ "ignore": [{ "snapshots": "api/**", "json_paths": ["$.a"] }], "threshold": 0.1 }));
        let wider =
            make(serde_json::json!({ "ignore": [{ "snapshots": "**", "json_paths": ["$.a"] }], "threshold": 0.1 }));
        let higher =
            make(serde_json::json!({ "ignore": [{ "snapshots": "api/**", "json_paths": ["$.a"] }], "threshold": 0.3 }));
        let fewer = make(serde_json::json!({ "ignore": [], "threshold": 0.05 }));
        let (b, w, h, l) =
            (base.settings(&project), wider.settings(&project), higher.settings(&project), fewer.settings(&project));
        assert!(w.hides_more_than(&b));
        assert!(h.hides_more_than(&b));
        assert!(!l.hides_more_than(&b));
        assert!(!b.hides_more_than(&b));
        assert_eq!(b.unmatched_rules(["invoices/show"]).len(), 1);
        assert!(b.unmatched_rules(["api/invoices/show"]).is_empty());

        // A build without a file uses the project's settings.
        let (_, _) = call(&request, t, "create_build", serde_json::json!({ "commit": "def", "branch": "main" })).await;
        let plain = builds::Model::find_by_number(&ctx.db, project.id, 3).await.unwrap();
        let regs = plain.register_snapshots(&ctx.db, &project, "test", &[text("other", None)]).await.unwrap();
        let settings = plain.settings(&project);
        assert_eq!(settings.ci_mode(), "strict");
        assert_eq!(serde_json::to_value(settings.applied_rules(&regs[0].snapshot)).unwrap()[0]["source"], "project");
        assert_eq!(settings.renderer_key(None, "v1"), format!("{}/{}dpi/v1", project.renderer, project.dpi));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn get_build_pages_long_lists_and_get_snapshot_finds_a_unique_name_without_its_platform() {
    request::<App, _, _>(|request, ctx| async move {
        use visualci_server::models::{builds, snapshots};
        let f = fixture(&ctx).await;
        let t = &f.project_token;
        let (err, created) =
            call(&request, t, "create_build", serde_json::json!({ "commit": "abc", "branch": "main" })).await;
        assert!(!err, "{created}");
        let project = projects::Model::find_by_slugs(&ctx.db, &f.org, "pdfs").await.unwrap();
        let build = builds::Model::find_by_number(&ctx.db, project.id, 1).await.unwrap();
        let snap = |name: String, platform: &str| {
            serde_json::from_value::<snapshots::SnapshotParams>(serde_json::json!({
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
        build.register_snapshots(&ctx.db, &project, "test", &params).await.unwrap();

        let (err, got) =
            call(&request, t, "get_build", serde_json::json!({ "build": "1", "include_unchanged": true })).await;
        assert!(!err, "{got}");
        assert_eq!(got["snapshots"].as_array().unwrap().len(), 30);
        assert_eq!(got["listed"], "1 to 30 of 42");
        assert_eq!(got["next_offset"], 30);
        let groups = got["groups"].as_array().unwrap();
        assert!(groups.iter().any(|g| g["prefix"] == "screenshots/home/" && g["count"] == 35), "{groups:?}");
        assert!(got["snapshots"][0]["url"].as_str().unwrap().contains("/builds/1/snapshots/"));
        let (_, rest) = call(
            &request,
            t,
            "get_build",
            serde_json::json!({ "build": "1", "include_unchanged": true, "offset": 30 }),
        )
        .await;
        assert_eq!(rest["snapshots"].as_array().unwrap().len(), 12);
        assert!(rest["next_offset"].is_null());

        // A name on two platforms needs one; a wrong platform says which there are.
        let (err, e) = call(&request, t, "get_snapshot", serde_json::json!({ "build": "1", "name": "twice" })).await;
        assert!(err && e.to_string().contains("several platforms"), "{e}");
        let (err, e) = call(
            &request,
            t,
            "get_snapshot",
            serde_json::json!({ "build": "1", "name": "api/1", "platform": "chrome" }),
        )
        .await;
        assert!(err && e.to_string().contains("no platform"), "{e}");
        let (err, e) = call(&request, t, "get_snapshot", serde_json::json!({ "build": "1", "name": "missing" })).await;
        assert!(err && e.to_string().contains("no snapshot"), "{e}");

        // A build number as a number, and a snapshot by the id get_build lists (no platform needed).
        let (err, by_number) =
            call(&request, t, "get_build", serde_json::json!({ "build": 1, "include_unchanged": true })).await;
        assert!(!err, "{by_number}");
        let twice = by_number["snapshots"]
            .as_array()
            .unwrap()
            .iter()
            .chain(rest["snapshots"].as_array().unwrap())
            .find(|s| s["name"] == "twice")
            .unwrap()
            .clone();
        let (err, one) = call(&request, t, "get_snapshot", serde_json::json!({ "build": 1, "id": twice["id"] })).await;
        assert!(!err, "{one}");
        let (err, one) =
            call(&request, t, "get_snapshot", serde_json::json!({ "build": "#1", "name": twice["id"] })).await;
        assert!(!err, "{one}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn takes_feedback_and_says_what_a_bad_report_is_missing() {
    request::<App, _, _>(|request, ctx| async move {
        use sea_orm::EntityTrait;
        let f = fixture(&ctx).await;
        let report = serde_json::json!({
            "action": "feedback", "title": "Diff regions cover the whole page", "kind": "confusing",
            "description": "A tiled watermark outlines every region. Token vci_abcdefghijklmnopqrstuvwxyz0123 leaked here.",
            "impact": "friction", "idempotency_key": "k1",
        });
        let (err, first) = call(&request, &f.user_token, "support_send", report.clone()).await;
        assert!(!err, "{first}");
        assert!(first["feedback"]["id"].as_str().unwrap().starts_with("fb_"));
        assert_eq!(first["duplicate"], false);
        assert!(first["follow_up"].as_str().unwrap().starts_with("Nobody replies"));
        let (_, again) = call(&request, &f.user_token, "support_send", report).await;
        assert_eq!(again["duplicate"], true);
        assert_eq!(again["feedback"]["id"], first["feedback"]["id"]);

        let stored = visualci_server::models::feedback::Entity::find().one(&ctx.db).await.unwrap().unwrap();
        assert!(stored.description.contains("[redacted]"), "{}", stored.description);
        assert!(!stored.description.contains("vci_abc"));
        assert_eq!(stored.channel, "mcp");

        let (err, msg) = call(
            &request,
            &f.project_token,
            "support_send",
            serde_json::json!({ "action": "feedback", "title": "Something", "description": "x" }),
        )
        .await;
        assert!(err);
        let msg = msg.as_str().unwrap();
        assert!(msg.contains("needs title (3 to 200 characters), kind"), "{msg}");
        assert!(msg.contains("kind is missing"), "{msg}");

        let response = request
            .post("/api/v1/support/feedback")
            .add_header("authorization", format!("Bearer {}", f.project_token))
            .json(&serde_json::json!({ "title": "CLI install", "kind": "docs", "description": "The README is out of date." }))
            .await;
        assert_eq!(response.status_code(), 200, "{}", response.text());
        let response = request
            .post("/api/v1/support/feedback")
            .add_header("authorization", format!("Bearer {}", f.project_token))
            .json(&serde_json::json!({ "title": "x" }))
            .await;
        assert_eq!(response.status_code(), 400);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_free_organization_over_its_allowance_gets_a_failed_build_that_says_why() {
    request::<App, _, _>(|request, ctx| async move {
        use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};
        let f = fixture(&ctx).await;
        let org = organizations::Model::find_by_slug(&ctx.db, &f.org).await.unwrap();
        organizations::Model::spend(&ctx.db, org.id, 25_000, "build", Some("earlier builds"), None).await.unwrap();
        let t = &f.project_token;
        // Out of credits from the start: whoami and the new build say so, with what fixes it.
        let (_, me) = call(&request, t, "whoami", serde_json::json!({})).await;
        assert_eq!(me["blocked"]["reason"], "out_of_credits", "{me}");
        let (_, created) =
            call(&request, t, "create_build", serde_json::json!({ "commit": "abc", "branch": "main" })).await;
        assert_eq!(created["blocked"]["reason"], "out_of_credits", "{created}");
        let (err, done) = call(&request, t, "finalize_build", serde_json::json!({ "build": "1" })).await;
        assert!(!err, "{done}");
        assert_eq!(done["state"], "failed");
        assert!(done["error"].as_str().unwrap().contains("this month's 25,000 credits on the Free plan"), "{done}");
        let blocked = &done["blocked"];
        assert_eq!(blocked["credits_used"], 25_000, "{blocked}");
        assert_eq!(blocked["credits_limit"], 25_000);
        assert_eq!(blocked["fixes"][0]["action"], "upgrade");
        assert!(blocked["fixes"][0]["url"].as_str().unwrap().ends_with(&format!("/{}/billing", f.org)), "{blocked}");
        let message = blocked["message"].as_str().unwrap();
        assert!(
            message.contains("is out of VisualCI credits until") && message.contains("upgrade to Team"),
            "{message}"
        );
        assert!(blocked["renews_at"].is_string());

        // On Team the same usage is fine.
        let mut team =
            organizations::Entity::find_by_id(org.id).one(&ctx.db).await.unwrap().unwrap().into_active_model();
        team.plan = Set("team".to_string());
        team.update(&ctx.db).await.unwrap();
        call(&request, t, "create_build", serde_json::json!({ "commit": "def", "branch": "main" })).await;
        let (_, done) =
            call(&request, t, "finalize_build", serde_json::json!({ "build": "2", "allow_empty": true })).await;
        assert_ne!(done["state"], "failed", "{done}");
        assert!(done["blocked"].is_null(), "{done}");
        // The build that stopped says the organization has credits again.
        let (_, first) = call(&request, t, "get_build", serde_json::json!({ "build": "1" })).await;
        assert_eq!(first["blocked"]["resolved"], true, "{first}");
        let (_, me) = call(&request, t, "whoami", serde_json::json!({})).await;
        assert!(me["blocked"].is_null(), "{me}");

        let plans: serde_json::Value = request.get("/api/ui/billing/plans").await.json();
        assert_eq!(plans["plans"][0]["included_credits"], 25000);
        assert_eq!(plans["plans"][1]["price_cents"], 2900);
        assert_eq!(plans["credit_pack"]["price_cents"], 1500);
        assert_eq!(plans["credit_pack"]["credits"], 500_000);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn staff_plan_records_usage_but_never_runs_out() {
    request::<App, _, _>(|request, ctx| async move {
        use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
        let f = fixture(&ctx).await;
        let org = organizations::Model::find_by_slug(&ctx.db, &f.org).await.unwrap();
        let mut staff = org.clone().into_active_model();
        staff.plan = Set("staff".to_string());
        staff.update(&ctx.db).await.unwrap();

        // Far past any allowance: pack credits untouched, usage still recorded, never out of credits.
        organizations::Model::spend(&ctx.db, org.id, 50_000_000, "build", None, None).await.unwrap();
        let o = organizations::Model::find_by_id(&ctx.db, org.id).await.unwrap();
        assert_eq!(o.credits_balance, 0);
        assert_eq!(o.credits_this_month(&ctx.db).await.unwrap(), 50_000_000);
        assert!(!o.out_of_credits(&ctx.db).await.unwrap());
        let usage = o.usage(&ctx.db).await.unwrap();
        assert_eq!(usage["unlimited"], true);
        assert_eq!(usage["out_of_credits"], false);
        assert_eq!(usage["plan"]["id"], "staff", "{usage}");

        // Builds still finish.
        let t = &f.project_token;
        call(&request, t, "create_build", serde_json::json!({ "commit": "abc", "branch": "main" })).await;
        let (_, done) =
            call(&request, t, "finalize_build", serde_json::json!({ "build": "1", "allow_empty": true })).await;
        assert_ne!(done["state"], "failed", "{done}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn team_uses_its_allowance_first_then_pack_credits_and_stops_when_both_run_out() {
    request::<App, _, _>(|request, ctx| async move {
        use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
        let f = fixture(&ctx).await;
        let org = organizations::Model::find_by_slug(&ctx.db, &f.org).await.unwrap();
        let mut team = org.clone().into_active_model();
        team.plan = Set("team".to_string());
        team.update(&ctx.db).await.unwrap();
        let reload = |ctx: &loco_rs::app::AppContext| {
            let ctx = ctx.clone();
            async move { organizations::Model::find_by_id(&ctx.db, org.id).await.unwrap() }
        };

        // Within the allowance, pack credits aren't touched.
        assert!(organizations::Model::add_purchased_credits(&ctx.db, org.id, 500_000, "packs: cs_1").await.unwrap());
        assert!(!organizations::Model::add_purchased_credits(&ctx.db, org.id, 500_000, "packs: cs_1").await.unwrap());
        organizations::Model::spend(&ctx.db, org.id, 900_000, "build", None, None).await.unwrap();
        assert_eq!(reload(&ctx).await.credits_balance, 500_000);

        // Past it, the rest comes from packs.
        organizations::Model::spend(&ctx.db, org.id, 300_000, "build", None, None).await.unwrap();
        let o = reload(&ctx).await;
        assert_eq!(o.credits_balance, 300_000);
        assert_eq!(o.credits_left(&ctx.db).await.unwrap(), 300_000);
        assert!(!o.out_of_credits(&ctx.db).await.unwrap());

        // With both used up (and no Stripe here to reload), finalizing fails the build and says what to do.
        organizations::Model::spend(&ctx.db, org.id, 300_000, "build", None, None).await.unwrap();
        let o = reload(&ctx).await;
        assert!(o.out_of_credits(&ctx.db).await.unwrap());
        let usage = o.usage(&ctx.db).await.unwrap();
        assert_eq!(usage["out_of_credits"], true);
        assert_eq!(usage["pack_credits"], 0);
        let t = &f.project_token;
        call(&request, t, "create_build", serde_json::json!({ "commit": "abc", "branch": "main" })).await;
        let (_, done) = call(&request, t, "finalize_build", serde_json::json!({ "build": "1" })).await;
        assert_eq!(done["state"], "failed", "{done}");
        assert!(done["error"].as_str().unwrap().contains("Buy a credit pack"), "{done}");
        let actions: Vec<&str> =
            done["blocked"]["fixes"].as_array().unwrap().iter().filter_map(|f| f["action"].as_str()).collect();
        assert_eq!(actions, ["buy_pack", "turn_on_auto_buy"], "{done}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn get_skill_lists_the_skills_and_returns_one() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let (err, list) = call(&request, &f.project_token, "get_skill", serde_json::json!({})).await;
        assert!(!err, "{list}");
        let names: Vec<&str> = list["skills"].as_array().unwrap().iter().filter_map(|s| s["name"].as_str()).collect();
        assert!(names.contains(&"visualci") && names.contains(&"visualci-jenkins"), "{names:?}");

        let (err, skill) =
            call(&request, &f.project_token, "get_skill", serde_json::json!({ "name": "visualci-jenkins" })).await;
        assert!(!err, "{skill}");
        assert!(skill.as_str().unwrap().contains("# Jenkins"), "{skill}");

        let (err, missing) = call(&request, &f.project_token, "get_skill", serde_json::json!({ "name": "nope" })).await;
        assert!(err, "{missing}");
    })
    .await;
}

/// The comment tools: start a thread pinned to a point, list it (with the agent as author), reply, edit, resolve and
/// delete, and get_build lists open threads.
#[tokio::test]
#[serial]
async fn agents_comment_on_snapshots_and_resolve_threads() {
    request::<App, _, _>(|request, ctx| async move {
        use base64::Engine;
        let f = fixture(&ctx).await;
        let t = &f.project_token;
        let (err, build) =
            call(&request, t, "create_build", serde_json::json!({ "commit": "abc", "branch": "feat" })).await;
        assert!(!err, "{build}");
        let text = "hello\n";
        {
            use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
            let sha = visualci_core::sha256_hex(text.as_bytes());
            let blob = visualci_server::models::blobs::Model::register(&ctx.db, &sha, 6, "text/plain").await.unwrap();
            let mut active = blob.into_active_model();
            active.uploaded_at = Set(Some(chrono::Utc::now().into()));
            active.update(&ctx.db).await.unwrap();
        }
        let content = base64::engine::general_purpose::STANDARD.encode(text);
        let (err, up) = call(
            &request,
            t,
            "upload_snapshots",
            serde_json::json!({ "build": 1, "files": [{ "name": "greeting", "content_base64": content, "filename": "greeting.txt" }] }),
        )
        .await;
        assert!(!err, "{up}");

        let (err, started) = call(
            &request,
            t,
            "post_comment",
            serde_json::json!({ "build": 1, "snapshot": "greeting", "page": 0, "anchor": { "kind": "point", "x": 20, "y": 30 },
                "body": "Is this greeting **meant** to change?" }),
        )
        .await;
        assert!(!err, "{started}");
        let thread = started["thread"].as_str().unwrap().to_string();
        let (err, bad) = call(
            &request,
            t,
            "post_comment",
            serde_json::json!({ "build": 1, "snapshot": "greeting", "anchor": { "kind": "point", "x": -2, "y": 0 }, "body": "x" }),
        )
        .await;
        assert!(err && bad.to_string().contains("pixels from the image's top left"), "{bad}");

        let (err, listed) = call(&request, t, "list_comments", serde_json::json!({ "build": 1 })).await;
        assert!(!err, "{listed}");
        assert_eq!(listed["branch"], "feat");
        let first = &listed["threads"][0];
        assert_eq!(first["snapshot"], "greeting");
        assert_eq!(first["anchor"]["kind"], "point");
        assert_eq!(first["comments"][0]["author"]["kind"], "agent", "{first}");
        let comment = first["comments"][0]["id"].as_str().unwrap().to_string();

        let (err, edited) =
            call(&request, t, "update_comment", serde_json::json!({ "comment": comment, "body": "Is this change meant?" })).await;
        assert!(!err && edited["body"] == "Is this change meant?", "{edited}");
        let (err, _) = call(&request, t, "post_comment", serde_json::json!({ "build": 1, "thread": thread, "body": "Yes." })).await;
        assert!(!err);
        let (_, b) = call(&request, t, "get_build", serde_json::json!({ "build": 1, "include_unchanged": true })).await;
        assert_eq!(b["open_comment_threads"].as_array().map(Vec::len), Some(1), "{b}");
        let (_, me) = call(&request, t, "whoami", serde_json::json!({})).await;
        assert_eq!(me["open_comment_threads"][0]["branch"], "feat", "{me}");

        let (err, r) = call(&request, t, "resolve_comment", serde_json::json!({ "thread": thread })).await;
        assert!(!err && r["resolved"] == true, "{r}");
        let (_, listed) = call(&request, t, "list_comments", serde_json::json!({ "build": 1 })).await;
        assert_eq!(listed["threads"], serde_json::json!([]), "resolved threads are left out by default");
        let (_, listed) = call(&request, t, "list_comments", serde_json::json!({ "build": 1, "include_resolved": true })).await;
        assert_eq!(listed["threads"][0]["resolved"], true);

        let (err, d) = call(&request, t, "delete_comment", serde_json::json!({ "comment": comment })).await;
        assert!(!err && d["thread_deleted"] == false, "{d}");
        let (err, _) = call(&request, t, "review", serde_json::json!({ "build": 1, "action": "approve", "comment": "nope" })).await;
        assert!(err, "a comment goes with reject");

        // `note` is an argument of `review` (its use is tested in comments.rs, on a finished build).
        let (err, r) = call(&request, t, "review", serde_json::json!({ "build": 1, "action": "approve", "note": "why" })).await;
        assert!(err && r.to_string().contains("finalize"), "the build isn't finished, but the note was read: {r}");
    })
    .await;
}

/// A project token is CI's: it sends builds, reviews and comments, but can't mint tokens, change the project's
/// settings or see the organization's members, so a leaked CI secret can't keep itself alive or loosen the checks.
#[tokio::test]
#[serial]
async fn a_project_token_acts_as_a_member_not_an_admin() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let t = &f.project_token;
        let (err, r) = call(&request, t, "create_project_token", serde_json::json!({ "name": "spare" })).await;
        assert!(err, "no new tokens: {r}");
        let (err, r) = call(&request, t, "update_project", serde_json::json!({ "ci_mode": "review" })).await;
        assert!(err, "no settings: {r}");
        let (err, org) = call(&request, t, "get_organization", serde_json::json!({ "org": f.org })).await;
        assert!(!err, "{org}");
        assert_eq!(org["members"], serde_json::json!([]), "no members' emails");
        assert_eq!(org["projects"].as_array().map(Vec::len), Some(1), "only its own project: {org}");
        let (_, orgs) = call(&request, t, "list_organizations", serde_json::json!({})).await;
        assert_eq!(orgs["organizations"][0]["projects"], serde_json::json!(["pdfs"]));
        // A person's token still can.
        let (err, r) = call(
            &request,
            &f.user_token,
            "create_project_token",
            serde_json::json!({ "project": format!("{}/pdfs", f.org), "name": "spare" }),
        )
        .await;
        assert!(!err, "{r}");
    })
    .await;
}

/// A pull request where nothing changed gets no comment by default; `comment_when_unchanged` turns that on.
#[tokio::test]
#[serial]
async fn comments_when_nothing_changed_are_off_until_turned_on() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let project = format!("{}/pdfs", f.org);
        let (err, s) = call(&request, &f.user_token, "get_project", serde_json::json!({ "project": project })).await;
        assert!(!err && s["settings"]["comment_when_unchanged"] == false, "off by default: {s}");
        let (err, s) = call(
            &request,
            &f.user_token,
            "update_project",
            serde_json::json!({ "project": project, "comment_when_unchanged": true }),
        )
        .await;
        assert!(!err && s["settings"]["comment_when_unchanged"] == true, "{s}");
    })
    .await;
}

/// With "Tokens can approve" off, a project token can't approve, accept a variant or ignore a change; it can still
/// reject. A person's token can turn it off and on.
#[tokio::test]
#[serial]
async fn a_project_can_keep_approving_with_people() {
    request::<App, _, _>(|request, ctx| async move {
        let f = fixture(&ctx).await;
        let project = format!("{}/pdfs", f.org);
        let (err, s) = call(
            &request,
            &f.user_token,
            "update_project",
            serde_json::json!({ "project": project, "tokens_can_approve": false }),
        )
        .await;
        assert!(!err && s["settings"]["tokens_can_approve"] == false, "{s}");
        let t = &f.project_token;
        let (err, r) = call(&request, t, "review", serde_json::json!({ "build": 1, "action": "approve" })).await;
        assert!(err && r.to_string().contains("approving with people"), "{r}");
        let (err, r) = call(
            &request,
            t,
            "review_page",
            serde_json::json!({ "build": 1, "name": "x", "position": 0, "action": "ignore" }),
        )
        .await;
        assert!(err && r.to_string().contains("approving with people"), "{r}");
        // Rejecting isn't approving: it reaches the build (there's none here).
        let (err, r) = call(&request, t, "review", serde_json::json!({ "build": 1, "action": "reject" })).await;
        assert!(err && r.to_string().contains("no build"), "{r}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_local_build_waits_only_for_its_person_and_closes_after_a_week_idle() {
    request::<App, _, _>(|request, ctx| async move {
        use sea_orm::{ActiveModelTrait, ConnectionTrait, Set};
        use uuid::Uuid;
        use visualci_server::models::{_entities::memberships, builds};
        let f = fixture(&ctx).await;
        let org = organizations::Model::find_by_slug(&ctx.db, &f.org).await.unwrap();
        // Another member of the organization, with a token of their own.
        let bob = users::ActiveModel {
            pid: Set(Uuid::new_v4()),
            email: Set(format!("{}@example.com", Uuid::new_v4())),
            password: Set(String::new()),
            api_key: Set(format!("lo-{}", Uuid::new_v4())),
            name: Set("bob".to_string()),
            ..Default::default()
        }
        .insert(&ctx.db)
        .await
        .unwrap();
        memberships::ActiveModel {
            organization_id: Set(org.id),
            user_id: Set(bob.id),
            role: Set("member".to_string()),
            source: Set(visualci_server::models::memberships::CREATED.to_string()),
            ..Default::default()
        }
        .insert(&ctx.db)
        .await
        .unwrap();
        let bob_token = user_tokens::Model::generate(&ctx.db, bob.id, "agent").await.unwrap().1;

        // The owner's local run, and a CI build, both waiting for review.
        let project = format!("{}/pdfs", f.org);
        let create = |token: String, mode: &'static str, branch: &'static str| {
            let (request, project) = (&request, project.clone());
            async move {
                let (err, b) = call(
                    request,
                    &token,
                    "create_build",
                    serde_json::json!({ "project": project, "commit": "abc123", "branch": branch, "mode": mode }),
                )
                .await;
                assert!(!err, "{b}");
                b["number"].as_i64().unwrap()
            }
        };
        let local = create(f.user_token.clone(), "local", "my-branch").await;
        let ci = create(f.project_token.clone(), "ci", "main").await;
        let pid = projects::Model::find_by_slugs(&ctx.db, &f.org, "pdfs").await.unwrap().id;
        ctx.db
            .execute_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "UPDATE builds SET state = 'completed', conclusion = 'changes', review_state = 'pending' \
                 WHERE project_id = $1",
                [pid.into()],
            ))
            .await
            .unwrap();

        let waiting = |token: String| {
            let (request, project) = (&request, project.clone());
            async move {
                let (_, me) = call(request, &token, "whoami", serde_json::json!({})).await;
                let mut from_whoami: Vec<i64> =
                    me["waiting_for_review"].as_array().unwrap().iter().map(|b| b["build"].as_i64().unwrap()).collect();
                from_whoami.sort_unstable();
                let args = if token.starts_with("vci_") {
                    serde_json::json!({ "waiting_for_review": true })
                } else {
                    serde_json::json!({ "project": project, "waiting_for_review": true })
                };
                let (_, list) = call(request, &token, "list_builds", args).await;
                let mut from_list: Vec<i64> =
                    list["builds"].as_array().unwrap().iter().map(|b| b["number"].as_i64().unwrap()).collect();
                from_list.sort_unstable();
                assert_eq!(from_whoami, from_list, "whoami and list_builds agree");
                from_whoami
            }
        };
        let mut both = vec![local, ci];
        both.sort_unstable();
        assert_eq!(waiting(f.user_token.clone()).await, both, "the owner's own local run waits for them");
        assert_eq!(waiting(bob_token.clone()).await, vec![ci], "not for another member");
        assert_eq!(waiting(f.project_token.clone()).await, vec![ci], "nor for a project token");

        // A week with nothing happening: the local build leaves the waiting lists, saying why; the CI build stays.
        ctx.db
            .execute_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "UPDATE builds SET updated_at = now() - interval '8 days', created_at = now() - interval '8 days' \
                 WHERE project_id = $1",
                [pid.into()],
            ))
            .await
            .unwrap();
        ctx.db
            .execute_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "UPDATE snapshots SET updated_at = now() - interval '8 days' WHERE build_id IN \
                 (SELECT id FROM builds WHERE project_id = $1)",
                [pid.into()],
            ))
            .await
            .unwrap();
        let closed = builds::Model::close_idle_local(&ctx.db).await.unwrap();
        assert_eq!(closed.len(), 1);
        let b = builds::Model::find_by_id(&ctx.db, closed[0]).await.unwrap();
        assert_eq!((b.number as i64, b.review_state.as_str()), (local, "closed"));
        let warnings: Vec<String> = serde_json::from_value(b.warnings).unwrap();
        assert_eq!(warnings.last().map(String::as_str), Some(builds::LOCAL_IDLE));
        assert_eq!(waiting(f.user_token.clone()).await, vec![ci]);
    })
    .await;
}
