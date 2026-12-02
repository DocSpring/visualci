//! The hourly sync rechecks everyone with a GitHub identity: a membership GitHub no longer grants (here, its
//! organization's repository was unlinked) goes, one made by an invitation stays.

use app::forge::github_app::GithubApp;
use app::forge::sync::{Synced, sync_github};
use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn access_github_no_longer_grants_goes_within_the_hour(_app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let mut orgs = Vec::new();
    for (slug, source) in [("acme", "github"), ("invited", "invite")] {
        let org: i64 = db::query!(
            "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
             VALUES (gen_random_uuid(), {slug}, {slug}, now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        db::query!(
            "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
             VALUES ({org}, {ada_id}, 'member', {source}, now(), now())"
        )
        .insert()
        .await?;
        orgs.push(org);
    }
    let app = GithubApp { app_id: Some("1".into()), private_key_base64: None, webhook_secret: None };
    assert_eq!(sync_github(&app).await?, Synced { people: 1, changed: 1, failed: 0 });
    let left: Vec<i64> = db::query!("SELECT organization_id FROM memberships WHERE user_id = {ada_id}")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("organization_id"))
        .collect::<Result<_, _>>()?;
    assert_eq!(left, vec![orgs[1]], "the invited membership stays");
    Ok(())
}
