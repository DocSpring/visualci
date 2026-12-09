//! The screenshots' newcomer: Katherine, whose own organization has the GitHub App installed and no project yet, with
//! "How did you hear about VisualCI?" still to answer. The one state the survey shows in: below Projects, until the
//! organization's first project (`app/org/newcomer`).

use laravel::db;

use super::{seed_org, seed_user};

pub(super) async fn seed() -> laravel::Result<()> {
    let user = seed_user("Katherine Johnson", "katherine@example.com", "katherine").await?;
    let org = seed_org("katherine", "Katherine Johnson", user.id).await?;
    let (user_id, org_id, forge_user) = (user.id, org.id, format!("{}", 1000 + user.id));
    db::query!("UPDATE users SET heard_about_pending = true WHERE id = {user_id}").update().await?;
    let result = serde_json::json!({ "installation_id": "3", "account_login": "katherine", "organization": "katherine",
        "organization_created": true, "note": null })
    .to_string();
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id, \
           set_up_by, installed_by, setup_result) \
         VALUES ('3', {forge_user}, 'katherine', 'User', {org_id}, {user_id}, {forge_user}, {result}::jsonb)"
    )
    .insert()
    .await?;
    db::query!("INSERT INTO user_installations (user_id, installation_id) VALUES ({user_id}, '3')").insert().await?;
    Ok(())
}
