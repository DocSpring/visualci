//! The admin server's project tools (sc-12746): `list_projects` finds projects across every organization by forge,
//! visibility, open source status, repository and last build, and `recheck_project` asks the forge again about one
//! project's repository, answering what it had before and after. Each answer is checked against
//! tests/golden/mcp_admin.

use crate::mcp_admin::call;
use crate::oauth_client::{admin_resource, connect, token_of};

use app::models::User;
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

fn gitlab() -> Application {
    app::testing::configure().with_env("VISUALCI_GITLAB_BOT_TOKEN", "bot-token").create()
}

/// acme/web on gitlab.com (private, not open source), acme/docs on GitHub (public, open source, built today), and
/// beta/app with no repository.
async fn projects() -> laravel::Result<()> {
    db::query!("ALTER SEQUENCE projects_id_seq RESTART WITH 1").statement().await?;
    let acme = app::testing::fixtures::organization("acme").await?.id;
    let beta = app::testing::fixtures::organization("beta").await?.id;
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, public, repository_public, open_source, open_source_note, created_at, updated_at) VALUES \
         (gen_random_uuid(), {acme}, 'web', 'Web', 'gitlab', 'https://gitlab.com/acme/web', '9', 'bot', false, false, \
           false, 'Its repository is private.', now(), now()), \
         (gen_random_uuid(), {acme}, 'docs', 'Docs', 'github', 'https://github.com/acme/docs', '7', '42', true, true, \
           true, 'Public, MIT.', now(), now()), \
         (gen_random_uuid(), {beta}, 'app', 'App', NULL, NULL, NULL, NULL, false, false, false, NULL, now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO builds (pid, project_id, number, name, commit_sha, branch, state, created_at, updated_at) \
         SELECT gen_random_uuid(), id, 1, 'default', 'abc', 'main', 'completed', now(), now() FROM projects \
         WHERE slug = 'docs'"
    )
    .insert()
    .await?;
    Ok(())
}

fn names(answer: &serde_json::Value) -> Vec<String> {
    answer["projects"]
        .as_array()
        .map_or(vec![], |p| p.iter().filter_map(|p| p["project"].as_str().map(str::to_string)).collect())
}

#[laravel::test(app = gitlab)]
async fn staff_list_projects_by_forge_and_recheck_one_with_its_forge(app: Application) -> laravel::Result<()> {
    const TEST: &str = "staff_list_projects_by_forge_and_recheck_one_with_its_forge";
    projects().await?;
    let grace =
        create!(User { pid: laravel::str::uuid7(), name: "Grace", email: "grace@visualci.test", staff: true }).await?;
    let token = token_of(connect(&app, &grace, &admin_resource(), "admin").await);

    let (err, all) = call(&app, TEST, &token, "list_projects", json!({})).await;
    assert!(!err, "{all}");
    assert_eq!(names(&all), ["beta/app", "acme/docs", "acme/web"]);
    let cases = [
        (json!({ "forge": "GitLab" }), vec!["acme/web"]),
        (json!({ "forge": "none" }), vec!["beta/app"]),
        (json!({ "public": true }), vec!["acme/docs"]),
        (json!({ "open_source": false }), vec!["beta/app", "acme/web"]),
        (json!({ "repository": "GITLAB.com/" }), vec!["acme/web"]),
        (json!({ "built_within_days": 1 }), vec!["acme/docs"]),
    ];
    for (args, want) in cases {
        let (err, found) = call(&app, TEST, &token, "list_projects", args.clone()).await;
        assert!(!err, "{args}: {found}");
        assert_eq!(names(&found), want, "{args}");
    }
    // A page: the next starts after the last one listed.
    let (_, first) = call(&app, TEST, &token, "list_projects", json!({ "limit": 2 })).await;
    assert_eq!(names(&first), ["beta/app", "acme/docs"]);
    let next = first["next_after"].clone();
    let (_, rest) = call(&app, TEST, &token, "list_projects", json!({ "limit": 2, "after": next })).await;
    assert_eq!(names(&rest), ["acme/web"]);
    assert!(rest.get("next_after").is_none(), "{rest}");
    let (err, refused) = call(&app, TEST, &token, "list_projects", json!({ "forge": "svn" })).await;
    assert!(err && refused.as_str().is_some_and(|r| r.contains("forge is one of")), "{refused}");

    // gitlab.com says acme/web is public now, under MIT: the project follows it, and joins the open source pool.
    let licence = json!({ "key": "mit", "name": "MIT License" });
    let answer = json!({ "id": 9, "path": "web", "visibility": "public", "default_branch": "main",
        "web_url": "https://gitlab.com/acme/web", "license": licence,
        "license_url": "https://gitlab.com/acme/web/-/blob/main/LICENSE" });
    let _gitlab = client::fake().with("gitlab.com/api/v4/projects/9?license=true", answer).prevent_stray_requests();
    let args = json!({ "project": "acme/web", "reason": "created private before #754" });
    let (err, rechecked) = call(&app, TEST, &token, "recheck_project", args).await;
    assert!(!err, "{rechecked}");
    assert_eq!(rechecked["before"], json!({ "public": false, "open_source": false }));
    assert_eq!(rechecked["after"], json!({ "public": true, "open_source": true }));
    assert_eq!(rechecked["forge_said"], json!({ "repository_public": true, "note": "Public, MIT." }));

    // Refused: no reason, no repository, and no project of that name.
    let (err, _) = call(&app, TEST, &token, "recheck_project", json!({ "project": "acme/web", "reason": " " })).await;
    assert!(err);
    let args = json!({ "project": "beta/app", "reason": "a test" });
    let (err, none) = call(&app, TEST, &token, "recheck_project", args).await;
    assert!(err && none.as_str().is_some_and(|n| n.contains("isn't linked to a repository")), "{none}");
    let args = json!({ "project": "acme/nothing", "reason": "a test" });
    let (err, missing) = call(&app, TEST, &token, "recheck_project", args).await;
    assert!(err, "{missing}");
    let audited: i64 =
        db::query!("SELECT COUNT(*) FROM admin_audit WHERE tool = 'recheck_project'").scalar().await?.unwrap_or(0);
    assert_eq!(audited, 4, "every call is audited");
    Ok(())
}
