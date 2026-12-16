//! The setup checklist ticks itself from what happened, and an organization's admins can close it.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_checklist_follows_what_happened(app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {ada_id}, 'admin', 'created', now(), now())"
    )
    .insert()
    .await?;
    let state = app::auth::setup::state(org, Some(ada.pid)).await?;
    assert_eq!(state["next"], "install_github_app");
    let keys: Vec<&str> = state["steps"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["install_github_app", "connect_agent", "add_to_ci", "review_changes"]);
    // A used personal token ticks it for her; nobody's (a project token's view) never does
    db::query!(
        "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, last_used_at, created_at, updated_at) \
         VALUES ({ada_id}, 'laptop', 'h', 'vcu_abcdef', now(), now(), now())"
    )
    .insert()
    .await?;
    let ticked = app::auth::setup::state(org, Some(ada.pid)).await?;
    let ticked = (&ticked["steps"][1]["done"], &ticked["next"]);
    assert_eq!(ticked, (&json!(true), &json!("install_github_app")), "the App comes first: it makes the projects");
    assert_eq!(app::auth::setup::state(org, None).await?["steps"][1]["done"], false);
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge_installation, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', '7', now(), now())"
    )
    .insert()
    .await?;
    let state = app::auth::setup::state(org, Some(ada.pid)).await?;
    assert_eq!(state["steps"][0]["done"], true, "a project on the App's installation");
    assert_eq!(state["steps"][2]["done"], false, "no CI build yet");
    assert_eq!(state["next"], "add_to_ci");
    assert_eq!(state["complete"], false);

    assert_eq!(state["shown"], true, "shown until it's complete");

    let show = |user: &User, shown: bool| {
        app.post("/api/ui/orgs/acme/setup")
            .acting_as(user)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "shown": shown }))
    };
    show(&ada, false).await.assert_ok().assert_json_path("shown", false);
    show(&ada, true).await.assert_ok().assert_json_path("shown", true);
    // Only admins choose; anyone outside gets a 404
    let bob = create!(User { pid: laravel::str::uuid7(), name: "Bob", email: "bob@example.com", staff: false }).await?;
    let eve = create!(User { pid: laravel::str::uuid7(), name: "Eve", email: "eve@example.com", staff: false }).await?;
    let bob_id = bob.id;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {bob_id}, 'member', 'invite', now(), now())"
    )
    .insert()
    .await?;
    show(&bob, false).await.assert_status(403);
    show(&eve, false).await.assert_status(404);

    // Complete: hidden by default, every step ticked, and an admin can show it again
    db::query!("UPDATE organizations SET setup_shown = NULL WHERE id = {org}").update().await?;
    let project: i64 = db::query!("SELECT id FROM projects WHERE organization_id = {org}").scalar().await?.unwrap();
    let send = |number: i32, info: serde_json::Value| async move {
        db::query!(
            "INSERT INTO builds (pid, project_id, number, mode, branch, commit_sha, environment_info, created_at, \
               updated_at) VALUES (gen_random_uuid(), {project}, {number}, 'ci', 'main', 'abc', {info}, now(), now()) \
             RETURNING id"
        )
        .scalar::<i64>()
        .await
        .map(Option::unwrap)
    };
    // A build sent by hand isn't CI, though its mode says ci: an agent's over MCP (no environment_info), and
    // `visualci publish --mode ci` on a laptop (the user and machine)
    send(1, json!({})).await?;
    send(2, json!({ "user": "ada", "machine": "ada-laptop", "dirty": false })).await?;
    let state = app::auth::setup::state(org, Some(ada.pid)).await?;
    assert_eq!((&state["steps"][2]["done"], &state["next"]), (&json!(false), &json!("add_to_ci")), "{state}");
    assert!(!app::auth::setup::ci_build_seen(org).await?);
    // From CI, as the CLI sends it there: a provider, null when only CI=true said so
    let build = send(3, json!({ "provider": null, "job_url": null, "repository_url": null })).await?;
    assert!(app::auth::setup::ci_build_seen(org).await?);
    // Added to CI without a coding agent (nobody's view has none): the review is next, not the skipped agent step
    let state = app::auth::setup::state(org, None).await?;
    assert_eq!(state["steps"][1]["done"], false);
    assert_eq!(state["next"], "review_changes", "{state}");
    db::query!(
        "INSERT INTO reviews (build_id, user_id, action, created_at, updated_at) \
         VALUES ({build}, {ada_id}, 'approve', now(), now())"
    )
    .insert()
    .await?;
    let state = app::auth::setup::state(org, Some(ada.pid)).await?;
    assert_eq!(state["complete"], true);
    assert_eq!(state["next"], json!(null));
    assert!(state["steps"].as_array().unwrap().iter().all(|s| s["done"] == true), "{}", state["steps"]);
    assert_eq!(state["shown"], false, "hidden once complete");
    show(&ada, true).await.assert_ok().assert_json_path("shown", true).assert_json_path("complete", true);
    show(&ada, false).await.assert_ok().assert_json_path("shown", false);
    Ok(())
}

/// Someone signed in only with GitLab is offered a GitLab project first, never the GitHub App (a GitLab sign-up saw
/// "Install the GitHub App", 10 Dec 2026); someone signed in with both keeps the App's step.
#[laravel::test]
async fn a_gitlab_sign_in_starts_with_a_gitlab_project(_app: Application) -> laravel::Result<()> {
    let dee = create!(User { pid: laravel::str::uuid7(), name: "Dee", email: "dee@example.com", staff: false }).await?;
    let dee_id = dee.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({dee_id}, 'gitlab', '', '31', 'dee', now(), now())"
    )
    .insert()
    .await?;
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'dee', 'Dee', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let state = app::auth::setup::state(org, Some(dee.pid)).await?;
    let keys: Vec<&str> = state["steps"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["add_gitlab_project", "connect_agent", "add_to_ci", "review_changes"]);
    assert_eq!(state["next"], "add_gitlab_project");
    assert_eq!(state["gitlab_url"], "https://app.visualci.test/dee/repositories");
    // A project by hand doesn't tick it; a GitLab project does
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'hand', 'Hand', now(), now())"
    )
    .insert()
    .await?;
    assert_eq!(app::auth::setup::state(org, Some(dee.pid)).await?["steps"][0]["done"], false);
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'gitlab', now(), now())"
    )
    .insert()
    .await?;
    let state = app::auth::setup::state(org, Some(dee.pid)).await?;
    assert_eq!((&state["steps"][0]["done"], &state["next"]), (&json!(true), &json!("connect_agent")));
    // Once GitHub is linked too, the App's step is back (the GitHub picker links to GitLab's page)
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({dee_id}, 'github', '', '32', 'dee', now(), now())"
    )
    .insert()
    .await?;
    let state = app::auth::setup::state(org, Some(dee.pid)).await?;
    assert_eq!(state["steps"][0]["key"], "install_github_app");
    assert!(state.get("gitlab_url").is_none(), "{state}");
    // Nobody's view (a project token) is the GitHub one
    assert_eq!(app::auth::setup::state(org, None).await?["steps"][0]["key"], "install_github_app");
    Ok(())
}
