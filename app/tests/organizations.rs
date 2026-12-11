//! A new account gets its own organization and project (the SignedUp listener).

use app::auth::sign_in::SignedUp;
use app::models::{Membership, Organization, Project, User, slug_base, slug_from};
use app::testing::fixtures;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn user(name: &str, email: &str) -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
}

#[laravel::test]
async fn signing_up_makes_an_empty_organization(_app: Application) -> laravel::Result<()> {
    let ada = user("Ada Lovelace", "ada.l@example.com").await?;
    SignedUp { user_id: ada.id, via: "web".into() }.dispatch().await?;

    let org = Organization::query().filter(Organization::slug.eq("ada-l")).first().await?.expect("her organization");
    assert_eq!(org.name, "Ada Lovelace");
    let member = Membership::query().filter(Membership::organization_id.eq(org.id)).first().await?.expect("a member");
    assert_eq!((member.user_id, member.role.as_str(), member.source.as_str()), (ada.id, "admin", "created"));
    let projects: Vec<String> =
        Project::query().filter(Project::organization_id.eq(org.id)).get().await?.into_iter().map(|p| p.slug).collect();
    assert!(projects.is_empty(), "setting up the GitHub App makes its projects: {projects:?}");
    Ok(())
}

#[laravel::test]
async fn a_taken_slug_gets_a_number(_app: Application) -> laravel::Result<()> {
    fixtures::organization("ada").await?;
    let ada = user("Ada", "ada@example.com").await?;
    let org = Organization::create_personal(&ada).await?;
    assert_eq!(org.slug, "ada-2");
    Ok(())
}

#[test]
fn slugs_are_lowercase_dashed_and_never_reserved() {
    assert_eq!(slug_from("Ada.Lovelace__99"), "ada-lovelace-99");
    assert_eq!(slug_from("API"), "me", "a reserved path");
    assert_eq!(slug_from("???"), "me");
    // A new organization's first try keeps a reserved login's letters, and takes the next number
    assert_eq!(slug_base("VisualCI"), "visualci");
    assert_eq!(slug_base("???"), "me");
}
