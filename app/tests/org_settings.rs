//! The organization's settings page: admins rename it and set what new projects start with, members read it, anyone
//! outside gets a 404; members leave, except from their own organization, access the forge decides, or as its last
//! admin.

use app::models::User;
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn person(name: &str, email: &str) -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
}

async fn role_of(org: i64, user: &User) -> laravel::Result<Option<String>> {
    let id = user.id;
    db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {id}").scalar().await
}

#[laravel::test]
async fn admins_change_the_settings_and_new_projects_start_with_them(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let bob = person("Bob", "bob@example.com").await?;
    let eve = person("Eve", "eve@example.com").await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    fixtures::member(&org, &bob, "member").await?;
    let before = fixtures::project(&org, "old").await?;
    let patch = |user: &User, body: serde_json::Value| {
        app.patch("/api/ui/orgs/acme").acting_as(user).header("sec-fetch-site", "same-origin").json(body)
    };

    patch(&eve, json!({ "name": "Evil" })).await.assert_status(404);
    patch(&bob, json!({ "name": "Bob's" })).await.assert_status(403);
    patch(&ada, json!({ "name": "x".repeat(101) })).await.assert_status(422);
    patch(&ada, json!({ "project_threshold": 1.5 })).await.assert_status(422);
    patch(&ada, json!({ "name": " Acme Ltd ", "project_threshold": 0.1, "project_comment_when_unchanged": true }))
        .await
        .assert_ok()
        .assert_json_path("name", "Acme Ltd")
        .assert_json_path("slug", "acme")
        .assert_json_path("project_defaults.threshold", 0.1)
        .assert_json_path("project_defaults.comment_when_unchanged", true);
    // Fields left out stay as they are
    patch(&ada, json!({ "project_comment_when_unchanged": false }))
        .await
        .assert_ok()
        .assert_json_path("name", "Acme Ltd")
        .assert_json_path("project_defaults.threshold", 0.1);

    // Members read them; the page also names its installations
    let org_id = org.id;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id) \
         VALUES ('77', '1', 'acme-gh', 'Organization', {org_id})"
    )
    .insert()
    .await?;
    db::query!(
        "UPDATE projects SET forge = 'github', forge_installation = '77', repository_id = '501' WHERE organization_id = {org_id}"
    )
    .update()
    .await?;
    app.get("/api/ui/orgs/acme")
        .acting_as(&bob)
        .await
        .assert_ok()
        .assert_json_path("name", "Acme Ltd")
        .assert_json_path("personal", false)
        .assert_json_path("project_defaults.threshold", 0.1)
        .assert_json_path("github_installations.0.account_login", "acme-gh")
        .assert_json_path("github_installations.0.account_type", "Organization")
        .assert_json_path("github_installations.0.repositories", 1);

    // A project made now starts with the defaults; the one made before keeps its own
    let Ok(new) = app::domain::projects::create(org_id, "new", "New").await? else { panic!("not created") };
    assert!((new.threshold - 0.1).abs() < f64::EPSILON, "{}", new.threshold);
    assert!(!new.comment_when_unchanged);
    let old = app::models::Project::find_or_fail(before.id).await?;
    assert!(old.threshold.abs() < f64::EPSILON, "{}", old.threshold);
    // The organization's own pages aren't project slugs
    for slug in ["settings", "repositories", "billing"] {
        assert!(app::domain::projects::create(org_id, slug, slug).await?.is_err(), "{slug}");
    }
    Ok(())
}

#[laravel::test]
async fn members_leave_but_not_their_own_organization_forge_access_or_as_the_last_admin(
    app: Application,
) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let bob = person("Bob", "bob@example.com").await?;
    let linus = person("Linus", "linus@example.com").await?;
    let eve = person("Eve", "eve@example.com").await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    fixtures::member(&org, &bob, "member").await?;
    let (org_id, linus_id) = (org.id, linus.id);
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org_id}, {linus_id}, 'admin', 'github', now(), now())"
    )
    .insert()
    .await?;
    let leave = |user: &User, slug: &str| {
        app.post(format!("/api/ui/orgs/{slug}/leave"))
            .acting_as(user)
            .header("sec-fetch-site", "same-origin")
            .json(json!({}))
    };

    leave(&eve, "acme").await.assert_status(404);
    // Access from GitHub follows the repository: leaving would undo itself at the next sign-in
    leave(&linus, "acme").await.assert_status(422);
    leave(&bob, "acme").await.assert_ok();
    assert_eq!(role_of(org_id, &bob).await?, None);
    // Ada is the only admin by invitation or creation, but Linus is an admin too: she can go
    leave(&ada, "acme").await.assert_ok();

    // The last admin can't leave
    let solo = fixtures::organization("solo").await?;
    fixtures::member(&solo, &ada, "admin").await?;
    leave(&ada, "solo").await.assert_status(422);

    // Nor can anyone leave their own organization
    let own = fixtures::organization("bobs").await?;
    fixtures::member(&own, &bob, "member").await?;
    fixtures::member(&own, &eve, "admin").await?;
    let (own_id, bob_id) = (own.id, bob.id);
    db::query!("UPDATE users SET personal_organization_id = {own_id} WHERE id = {bob_id}").update().await?;
    leave(&bob, "bobs").await.assert_status(422);
    app.get("/api/ui/orgs/bobs").acting_as(&bob).await.assert_ok().assert_json_path("personal", true);
    Ok(())
}

/// An admin changes the slug. The old one keeps working: pages redirect, the API and project names accept it, and no
/// other organization can take it. Renaming back takes it out of the old slugs.
#[laravel::test]
async fn admins_change_the_slug_and_the_old_one_keeps_working(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let bob = person("Bob", "bob@example.com").await?;
    let org = fixtures::organization("acme").await?;
    let other = fixtures::organization("other").await?;
    fixtures::member(&org, &ada, "admin").await?;
    fixtures::member(&org, &bob, "member").await?;
    fixtures::member(&other, &ada, "admin").await?;
    fixtures::project(&org, "web").await?;
    let patch = |path: &str, user: &User, body: serde_json::Value| {
        app.patch(path).acting_as(user).header("sec-fetch-site", "same-origin").json(body)
    };

    patch("/api/ui/orgs/acme", &bob, json!({ "slug": "acme-hq" })).await.assert_status(403);
    patch("/api/ui/orgs/acme", &ada, json!({ "slug": "Not A Slug" })).await.assert_status(422);
    patch("/api/ui/orgs/acme", &ada, json!({ "slug": "api" })).await.assert_status(422);
    patch("/api/ui/orgs/acme", &ada, json!({ "slug": "other" })).await.assert_status(409);
    patch("/api/ui/orgs/acme", &ada, json!({ "slug": "acme-hq" }))
        .await
        .assert_ok()
        .assert_json_path("slug", "acme-hq");

    // The old slug still reaches it: the API answers with the new slug, and pages redirect
    app.get("/api/ui/orgs/acme").acting_as(&bob).await.assert_ok().assert_json_path("slug", "acme-hq");
    let page = app.get("/acme/web/builds?page=2").acting_as(&bob).await;
    page.assert_status(302);
    assert_eq!(page.header("location").unwrap_or_default(), "/acme-hq/web/builds?page=2");
    assert_eq!(page.header("cache-control").unwrap_or_default(), "no-store", "a rename back mustn't loop");
    // Someone outside a private organization isn't told its new slug
    let eve = person("Eve", "eve@example.com").await?;
    let outside = app.get("/acme/web").acting_as(&eve).await;
    assert!(outside.header("location").is_none(), "{:?}", outside.header("location"));
    assert_eq!(app::models::Organization::by_slug("acme").await?.map(|o| o.id), Some(org.id));

    // Nobody else takes the old slug, by creating an organization or renaming one
    app.post("/api/ui/orgs")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "acme", "name": "Acme 2" }))
        .await
        .assert_status(409);
    app.get("/api/ui/org-exists/acme").acting_as(&ada).await.assert_ok().assert_json_path("exists", true);
    patch("/api/ui/orgs/other", &ada, json!({ "slug": "acme" })).await.assert_status(409);

    // Renaming back, through the old slug: the slug is its own again, and the other one now redirects
    patch("/api/ui/orgs/acme", &ada, json!({ "slug": "acme" })).await.assert_ok().assert_json_path("slug", "acme");
    app.get("/acme/web").acting_as(&bob).await.assert_header_missing("location");
    assert_eq!(app::models::Organization::renamed_from("acme").await?, None);
    assert_eq!(app::models::Organization::renamed_from("acme-hq").await?.as_deref(), Some("acme"));
    Ok(())
}

/// A slug that's one of the app's own paths can't be taken, and a stray old-slug row for one never redirects it.
/// Renames are capped: each old slug stays reserved for good.
#[laravel::test]
async fn app_paths_stay_the_apps_and_renames_are_capped(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    let patch = |body: serde_json::Value| {
        app.patch("/api/ui/orgs/acme").acting_as(&ada).header("sec-fetch-site", "same-origin").json(body)
    };
    for path in ["oauth", "login", "claim", "metrics", "v1"] {
        app.post("/api/ui/orgs")
            .acting_as(&ada)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "slug": path, "name": "Taken" }))
            .await
            .assert_status(422);
        patch(json!({ "slug": path })).await.assert_status(422);
    }
    // An organization that had `oauth` before it was reserved: the OAuth page is never redirected
    let id = org.id;
    db::query!("INSERT INTO previous_organization_slugs (slug, organization_id) VALUES ('oauth', {id})")
        .insert()
        .await?;
    let page = app.get("/oauth/authorize?client_id=x").acting_as(&ada).await;
    assert!(page.header("location").is_none(), "{:?}", page.header("location"));
    db::query!("DELETE FROM previous_organization_slugs WHERE organization_id = {id}").delete().await?;

    let mut current = "acme".to_string();
    for n in 1..=app::models::MAX_PREVIOUS_SLUGS {
        let next = format!("acme-{n}");
        app.patch(format!("/api/ui/orgs/{current}"))
            .acting_as(&ada)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "slug": next }))
            .await
            .assert_ok();
        current = next;
    }
    app.patch(format!("/api/ui/orgs/{current}"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "acme-more" }))
        .await
        .assert_status(422);
    // Going back to a slug it had is still allowed
    app.patch(format!("/api/ui/orgs/{current}"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "acme" }))
        .await
        .assert_ok();
    Ok(())
}
