//! Creating an organization: its creator is its admin; slugs are checked and unique; five a day except for staff.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_creator_is_the_admin_and_creations_are_limited(app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let make = |slug: &str, name: &str| {
        app.post("/api/ui/orgs")
            .acting_as(&ada)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "slug": slug, "name": name }))
    };
    make("acme", " Acme ").await.assert_ok().assert_json_path("slug", "acme");
    let role: Option<String> = db::query!(
        "SELECT m.role FROM memberships m JOIN organizations o ON o.id = m.organization_id \
         WHERE o.slug = 'acme' AND o.name = 'Acme'"
    )
    .scalar()
    .await?;
    assert_eq!(role.as_deref(), Some("admin"));
    make("acme", "Another").await.assert_status(409);
    make("api", "Reserved").await.assert_status(422);
    make("Bad Slug", "x").await.assert_status(422);
    make("blank", "  ").await.assert_status(422);
    // A new account's first organization is its own; four more today, then the limit.
    for n in 2..=5 {
        make(&format!("acme-{n}"), "Acme").await.assert_ok();
    }
    make("acme-6", "Acme").await.assert_ok();
    make("acme-7", "Acme").await.assert_status(422);
    Ok(())
}

/// An organization's page: its projects with their newest build, usage, members, and for admins the billing email and
/// invitations; a 404 for anyone outside it. `org-exists` says whether a slug is taken.
#[laravel::test]
async fn members_see_the_organizations_page(app: Application) -> laravel::Result<()> {
    use app::testing::fixtures;
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let bob = create!(User { pid: laravel::str::uuid7(), name: "Bob", email: "bob@example.com", staff: false }).await?;
    let eve = create!(User { pid: laravel::str::uuid7(), name: "Eve", email: "eve@example.com", staff: false }).await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    fixtures::member(&org, &bob, "member").await?;
    fixtures::project(&org, "web").await?;
    let org_id = org.id;
    db::query!("UPDATE organizations SET billing_email = 'billing@acme.test' WHERE id = {org_id}").update().await?;

    let page = app.get("/api/ui/orgs/acme").acting_as(&ada).await;
    page.assert_ok()
        .assert_json_path("slug", "acme")
        .assert_json_path("role", "admin")
        .assert_json_path("billing_email", "billing@acme.test")
        .assert_json_path("projects.0.slug", "web")
        .assert_json_path("projects.0.last_build", json!(null))
        .assert_json_path("usage_by_project.0.project", "web")
        .assert_json_path("gitlab_instances_enabled", false);
    assert_eq!(page.json()["members"].as_array().map(Vec::len), Some(2));
    assert!(page.json()["usage"]["plan"]["name"].is_string(), "{}", page.json()["usage"]);

    let as_member = app.get("/api/ui/orgs/acme").acting_as(&bob).await;
    as_member.assert_ok().assert_json_path("role", "member").assert_json_path("billing_email", json!(null));
    app.get("/api/ui/orgs/acme").acting_as(&eve).await.assert_status(404);

    app.get("/api/ui/org-exists/acme").acting_as(&eve).await.assert_ok().assert_json_path("exists", true);
    app.get("/api/ui/org-exists/nobody").acting_as(&eve).await.assert_ok().assert_json_path("exists", false);
    Ok(())
}
