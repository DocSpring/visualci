//! A GitHub repository the App loses (sc-11971): taken out of the installation, or the App uninstalled. The webhook
//! unlinks the project at once, and its page says why with the fix until it's linked again.

use crate::installations::{ada, deliver, github};
use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;

/// The link beside a project's lost-link line: its label and URL.
async fn fix_of(id: i64) -> laravel::Result<Option<(String, String)>> {
    let project = app::models::Project::find(id).await?.expect("the project");
    Ok(app::forge::link_lost::fix(&project).await?.map(|f| (f.label, f.url)))
}

/// A project's installation, and what its page says about the lost link.
async fn lost(id: i64) -> laravel::Result<(Option<String>, Option<String>)> {
    let row = db::query!("SELECT forge_installation, link_lost FROM projects WHERE id = {id}").select_one().await?;
    let row = row.expect("the project");
    Ok((row.try_get("forge_installation")?, row.try_get("link_lost")?))
}

/// A repository taken out of the installation, or the App uninstalled: the project is unlinked at once, and its page
/// says why with the fix until the App has the repository again (sc-11971).
#[laravel::test(app = github)]
async fn a_repository_the_app_loses_is_unlinked_with_the_fix(app: Application) -> laravel::Result<()> {
    let (ada, org) = ada().await?;
    let (org_id, ada_id) = (org.id, ada.id);
    let mut ids = Vec::new();
    for (slug, repository_id) in [("web", "42"), ("api", "43")] {
        let url = format!("https://github.com/ada/{slug}");
        let id: Option<i64> = db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
               forge_installation, linked_by, created_at, updated_at) \
             VALUES (gen_random_uuid(), {org_id}, {slug}, {slug}, 'github', {url}, {repository_id}, '7', {ada_id}, now(), \
               now()) RETURNING id"
        )
        .scalar()
        .await?;
        ids.push(id.expect("a project"));
    }
    let account = json!({ "id": 1001, "login": "ada", "type": "User" });
    let created = json!({ "action": "created", "installation": { "id": 7, "account": account }, "repositories": [] });
    deliver(&app, "installation", created).await.assert_ok();
    let removed = json!({ "action": "removed", "installation": { "id": 7, "account": account },
                          "repositories_removed": [{ "full_name": "ada/web", "id": 42 }] });
    deliver(&app, "installation_repositories", removed).await.assert_ok();
    let fix =
        "VisualCI's GitHub App can't see ada/web any more. Add the repository to the app's installation on GitHub.";
    assert_eq!(lost(ids[0]).await?, (None, Some(fix.to_string())));
    assert_eq!(lost(ids[1]).await?, (Some("7".to_string()), None), "still in the installation");
    let settings = "https://github.com/settings/installations/7";
    assert_eq!(fix_of(ids[0]).await?, Some(("Choose repositories on GitHub".into(), settings.into())));

    // Added back: linked again, and the line goes
    let _github = client::fake().with("api.github.com/app/installations/7", json!({ "id": 7 }));
    let added = json!({ "action": "added", "installation": { "id": 7, "account": account },
                        "repositories_added": [{ "full_name": "ada/web", "id": 42 }] });
    deliver(&app, "installation_repositories", added).await.assert_ok();
    assert_eq!(lost(ids[0]).await?, (Some("7".to_string()), None));

    let repositories = json!([{ "full_name": "ada/web", "id": 42 }, { "full_name": "ada/api", "id": 43 }]);
    let deleted =
        json!({ "action": "deleted", "installation": { "id": 7, "account": account }, "repositories": repositories });
    deliver(&app, "installation", deleted).await.assert_ok();
    let fix = "VisualCI's GitHub App was uninstalled from ada. Install it again on GitHub.";
    assert_eq!(lost(ids[0]).await?, (None, Some(fix.to_string())));
    assert_eq!(lost(ids[1]).await?, (None, Some(fix.to_string())));
    assert_eq!(fix_of(ids[1]).await?, Some(("Install the app on GitHub".into(), "/github/install/another".into())));
    Ok(())
}
