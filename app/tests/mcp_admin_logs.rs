//! The admin server's `logs` tool: one request's or one build's production lines from Loki (a stub here), the query
//! always pinned to VisualCI's namespace, secrets and emails masked, every call audited. Each answer is checked
//! against tests/golden/mcp_admin.

use crate::mcp_admin::{call, grace_token};

use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;
use serde_json::json;

fn with_loki() -> Application {
    app::testing::configure().with_env("VISUALCI_LOKI_URL", "http://loki.test/").create()
}

#[laravel::test(app = with_loki)]
async fn staff_read_one_requests_or_builds_lines_masked_and_pinned_to_visualci(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "staff_read_one_requests_or_builds_lines_masked_and_pinned_to_visualci";
    let token = grace_token(&app).await?;
    let org = app::testing::fixtures::organization("acme").await?.id;
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO builds (id, pid, project_id, number, name, commit_sha, branch, state, created_at, updated_at) \
         SELECT 987654321, gen_random_uuid(), id, 3, 'default', 'abc', 'main', 'completed', now(), now() FROM projects \
         WHERE slug = 'web' AND organization_id = {org}"
    )
    .insert()
    .await?;
    // Ada, whose email is in a line, with a fixed id so the masked line reads the same on every run
    db::query!(
        "INSERT INTO users (id, pid, name, email, created_at, updated_at) \
         VALUES (987654321, gen_random_uuid(), 'Ada', 'ada@visualci.test', now(), now())"
    )
    .insert()
    .await?;
    // Built here, so no scanner reads a token in the source.
    let github = format!("ghs_{}", "A1b2C3d4".repeat(5));
    let lines = json!([
        [
            "1765700000000000000",
            format!(
                r#"{{"level":"error","message":"sign-in by ada@visualci.test from 203.0.113.9 failed","fields":{{"token":"{github}"}}}}"#
            )
        ],
        [
            "1765700001000000000",
            r#"{"level":"error","message":"posting to https://hooks.slack.com/services/T0/B0/xyz failed"}"#
        ],
    ]);
    let loki = client::fake()
        .with(
            "loki.test/loki/api/v1/query_range*",
            json!({ "status": "success", "data": { "resultType": "streams",
            "result": [{ "stream": { "namespace": "visualci", "pod": "web-1" }, "values": lines }] } }),
        )
        .prevent_stray_requests();

    let args = json!({ "request_id": "460d02d5-955c-4eaf-ab27-88cce3348715", "reason": "feedback #31" });
    let (err, found) = call(&app, TEST, &token, "logs", args).await;
    assert!(!err, "{found}");
    let shown = found["lines"].to_string();
    assert!(!shown.contains("ghs_") && !shown.contains("ada@") && !shown.contains("hooks.slack.com"), "{shown}");
    assert!(shown.contains("203.0.113.x") && shown.contains("user:987654321"), "{shown}");
    assert_eq!(found["truncated"], json!(false), "2 lines of 50: {found}");
    let args = json!({ "request_id": "abc", "limit": 2, "reason": "two at most" });
    let (err, two) = call(&app, TEST, &token, "logs", args).await;
    assert!(!err && two["truncated"] == json!(true), "Loki sent all it was asked for: {two}");
    let (err, by_build) =
        call(&app, TEST, &token, "logs", json!({ "project": "acme/web", "build": 3, "reason": "stuck" })).await;
    assert!(!err, "{by_build}");
    assert!(by_build["query"].as_str().is_some_and(|q| q.contains(r#"context_build_id="987654321""#)), "{by_build}");
    // Every query Loki got selects VisualCI's namespace first
    let sent = loki.sent();
    assert_eq!(sent.len(), 3);
    for r in &sent {
        let url = url::Url::parse(r.url()).expect("a URL");
        let q = url.query_pairs().find(|(k, _)| k == "query").map(|(_, v)| v.into_owned()).unwrap_or_default();
        assert!(q.starts_with(r#"{namespace="visualci"}"#), "{q}");
    }

    // Refused: no key, both keys, a request id that could break out of the query, a level, no reason.
    let refusals = [
        json!({ "reason": "browse the logs" }),
        json!({ "request_id": "abc", "project": "acme/web", "build": 3, "reason": "both keys at once" }),
        json!({ "request_id": "x\"} or {namespace=\"talira\"", "reason": "break out of the query" }),
        json!({ "request_id": "abc", "level": "everything", "reason": "an unknown level" }),
        json!({ "project": "acme/web", "build": 99, "reason": "a build that is not there" }),
        json!({ "request_id": "abc", "reason": " " }),
    ];
    for args in refusals {
        let (err, why) = call(&app, TEST, &token, "logs", args.clone()).await;
        assert!(err, "{args}: {why}");
    }
    assert_eq!(loki.sent().len(), 3, "a refused call never reaches Loki");
    let audited: i64 = db::query!("SELECT COUNT(*) FROM admin_audit WHERE tool = 'logs'").scalar().await?.unwrap_or(0);
    assert_eq!(audited, 9, "every call is audited");
    Ok(())
}

#[laravel::test]
async fn without_a_loki_url_logs_say_they_arent_connected(app: Application) -> laravel::Result<()> {
    const TEST: &str = "without_a_loki_url_logs_say_they_arent_connected";
    let token = grace_token(&app).await?;
    let (err, why) = call(&app, TEST, &token, "logs", json!({ "request_id": "abc", "reason": "a test" })).await;
    assert!(err && why.as_str().is_some_and(|w| w.contains("aren't connected")), "{why}");
    Ok(())
}
