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
    assert_eq!(state["next"], "connect_agent");
    db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge_installation, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', '7', now(), now())"
    )
    .insert()
    .await?;
    let state = app::auth::setup::state(org, Some(ada.pid)).await?;
    assert_eq!(state["steps"][1]["done"], true);
    assert_eq!(state["steps"][2]["done"], true);
    assert_eq!(state["complete"], false);

    let close = |dismissed: bool| {
        app.post("/api/ui/orgs/acme/setup")
            .acting_as(&ada)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "dismissed": dismissed }))
    };
    close(true).await.assert_ok().assert_json_path("dismissed", true);
    close(false).await.assert_ok().assert_json_path("dismissed", false);
    Ok(())
}
