//! The screenshots' newcomer: Katherine, whose own organization has the GitHub App installed and no project yet, with
//! "How did you hear about VisualCI?" still to answer. The one state the survey shows in: below Projects, until the
//! organization's first project (`app/org/newcomer`). The App covers only the one repository she picked on GitHub, so
//! the repository picker says a repository made since is chosen there (`app/repositories/selected`).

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
           set_up_by, installed_by, setup_result, repository_selection) \
         VALUES ('3', {forge_user}, 'katherine', 'User', {org_id}, {user_id}, {forge_user}, {result}::jsonb, 'selected')"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO user_installations (user_id, installation_id, repositories_listed, repositories_total) \
         VALUES ({user_id}, '3', 1, 1)"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO user_repositories (user_id, installation_id, repository_id, full_name, permission, private) \
         VALUES ({user_id}, '3', '950', 'katherine/portfolio', 'admin', true)"
    )
    .insert()
    .await?;
    Ok(())
}
