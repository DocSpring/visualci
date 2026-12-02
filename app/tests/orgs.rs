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
