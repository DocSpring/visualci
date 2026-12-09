//! Agents' near misses (sc-11821): an argument sent under the name another tool's output uses runs as the tool's own,
//! with a note naming the real one, and a project the caller can't see is answered with the projects it can.

use super::*;

#[laravel::test]
async fn names_agents_reach_for_run_with_a_note_and_a_missing_project_lists_the_closest(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "names_agents_reach_for_run_with_a_note_and_a_missing_project_lists_the_closest";
    let f = fixture().await?;
    let (u, p) = (&f.user_token, &f.project_token);
    let (err, build) = call(&app, TEST, p, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{build}");
    let id = build["id"].as_str().unwrap().to_string();
    let (err, done) = call(&app, TEST, p, "finalize_build", json!({ "build": id, "allow_empty": true })).await;
    assert!(!err, "{done}");

    // `number`, as list_builds names it: the build comes back, with the note first in the content.
    let project = format!("{}/pdfs", f.org);
    let (_, raw) = raw_call(&app, u, "get_build", json!({ "project": project, "number": 1 })).await;
    assert_eq!(raw["isError"], json!(false), "{raw}");
    assert_eq!(raw["content"][0]["text"], "Read `number` as `build`: get_build takes `build`.", "{raw}");
    assert_eq!(raw["structuredContent"]["number"], 1, "{raw}");

    // `snapshot` for get_snapshot's `name`: read, so the answer is about the snapshot, not the argument.
    let (_, raw) = raw_call(&app, u, "get_snapshot", json!({ "project": project, "build": 1, "snapshot": "x" })).await;
    let text = raw.to_string();
    assert!(text.contains("Read `snapshot` as `name`") && !text.contains("doesn't take"), "{raw}");

    // Both names: `number` is refused, as any unknown argument is.
    let (err, both) = call(&app, TEST, u, "get_build", json!({ "project": project, "number": 1, "build": 1 })).await;
    assert!(err && both.as_str().unwrap().starts_with("get_build doesn't take `number`."), "{both}");

    // A project the caller can't see: the ones it can, the same name first.
    let (err, missing) = call(&app, TEST, u, "get_project", json!({ "project": "elsewhere/pdfs" })).await;
    assert!(err, "{missing}");
    assert_eq!(
        missing.as_str().unwrap(),
        format!("no project elsewhere/pdfs that you can see. Projects you can see: {0}/pdfs, {0}/shots", f.org)
    );
    Ok(())
}

/// The whole `result` of a call, for the content blocks `call` folds into one value.
async fn raw_call(app: &Application, token: &str, tool: &str, args: Value) -> (bool, Value) {
    let response = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }),
        )
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let result = response.json()["result"].clone();
    (result["isError"].as_bool().unwrap_or(false), result)
}
