//! An agent's first build, sent over MCP, isn't CI: setup still asks for CI, and finalize_build's answer says it's the
//! next step, until a build comes from CI (a first-run stall, 16 Dec 2026).

use super::*;

#[laravel::test]
async fn a_build_sent_by_hand_leaves_ci_as_the_next_step(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_build_sent_by_hand_leaves_ci_as_the_next_step";
    let f = fixture().await?;
    let (t, project) = (&f.user_token, format!("{}/pdfs", f.org));
    let send = |number: i32| {
        let args = json!({ "project": project, "commit": format!("c{number}"), "branch": "main" });
        let files = json!({ "project": project, "build": number.to_string(),
            "files": [{ "name": "greeting", "content_base64": "aGVsbG8=", "filename": "greeting.txt" }] });
        let done = json!({ "project": project, "build": number.to_string() });
        (args, files, done)
    };
    let (create, files, done) = send(1);
    assert!(!call(&app, TEST, t, "create_build", create).await.0);
    assert!(!call(&app, TEST, t, "upload_snapshots", files).await.0);
    let (err, finalized) = call(&app, TEST, t, "finalize_build", done).await;
    assert!(!err, "{finalized}");
    assert_eq!(finalized["mode"], "ci", "MCP's default");
    assert_eq!(finalized["next"]["step"], "add_to_ci", "{finalized}");
    let how = finalized["next"]["how"].as_str().unwrap_or_default();
    assert!(how.contains("get_skill") && how.contains("/docs/quick-start/#3-add-visualci-to-ci"), "{how}");
    let (_, me) = call(&app, TEST, t, "whoami", json!({})).await;
    let steps = &me["organizations"][0]["setup"]["steps"];
    assert_eq!(steps[2], json!({ "key": "add_to_ci", "done": false }), "{me}");

    // A build from CI, as the CLI sends one from GitHub Actions: the step is done, and the next answer has no next
    let project_id = f.project_id;
    let info = json!({ "provider": "github", "job_url": "https://github.com/acme/invoices/actions/runs/1",
        "repository_url": "https://github.com/acme/invoices", "image_os": "ubuntu24" });
    db::query!(
        "INSERT INTO builds (pid, project_id, number, mode, branch, commit_sha, environment_info, created_at, \
           updated_at) VALUES (gen_random_uuid(), {project_id}, 2, 'ci', 'main', 'c2', {info}, now(), now())"
    )
    .insert()
    .await?;
    let (create, files, done) = send(3);
    assert!(!call(&app, TEST, t, "create_build", create).await.0);
    assert!(!call(&app, TEST, t, "upload_snapshots", files).await.0);
    let (err, finalized) = call(&app, TEST, t, "finalize_build", done).await;
    assert!(!err, "{finalized}");
    assert!(finalized.get("next").is_none(), "{finalized}");
    let (_, me) = call(&app, TEST, t, "whoami", json!({})).await;
    let steps = &me["organizations"][0]["setup"]["steps"];
    assert_eq!(steps[2], json!({ "key": "add_to_ci", "done": true }), "{me}");
    Ok(())
}
