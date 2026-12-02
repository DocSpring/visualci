//! GitLab projects on an organization's own instance: they link with an access token (stored encrypted), VisualCI adds
//! each project's webhook with its own secret, and a delivery acts on that project alone, refused without its secret
//! or for another repository.

use app::forge::link::link_repository;
use app::models::{Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

fn with_key() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_SECRETS_KEY", "test-secrets-key")
        .with_env("VISUALCI_API_URL", "https://api.visualci.test")
        .create()
}

/// Ada, signed in with acme's instance at gitlab.example.com (77), admin of `acme` and its project `web`.
async fn ada_and_web() -> laravel::Result<(User, Project)> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'gitlab', 'https://gitlab.example.com', '77', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    app::forge::instances::upsert(org.id, "https://gitlab.example.com", "app-id", "app-secret", id).await?;
    let web = fixtures::project(&org, "web").await?;
    Ok((ada, web))
}

/// The instance's answers for acme/web, to its access token: a Maintainer, Ada a Maintainer, no hooks yet.
fn instance() -> client::HttpFake {
    client::fake()
        .with("gitlab.example.com/api/v4/projects/acme%2Fweb/hooks*", json!({ "id": 1 }))
        .with("gitlab.example.com/api/v4/projects/acme%2Fweb/members/all/77", json!({ "access_level": 40 }))
        .with(
            "gitlab.example.com/api/v4/projects/acme%2Fweb",
            json!({ "id": 5, "permissions": { "project_access": { "access_level": 40 } } }),
        )
}

#[laravel::test(app = with_key)]
async fn a_project_on_the_organizations_instance_links_with_a_token(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let api = instance();
    let url = "https://gitlab.example.com/acme/web";

    let refused = link_repository(web.clone(), &ada, url, None, false).await.unwrap_err();
    assert!(refused.to_string().contains("add an access token"), "{refused}");

    let linked = link_repository(web, &ada, url, Some(" glpat-secret "), false).await?;
    assert_eq!(linked.forge.as_deref(), Some("gitlab"));
    assert_eq!(linked.repository_url.as_deref(), Some(url));
    assert_eq!(linked.repository_id.as_deref(), Some("5"));
    assert_eq!(linked.forge_installation.as_deref(), Some("token"));
    let stored = linked.forge_token_enc.clone().expect("the token stored");
    assert!(!stored.contains("glpat"), "stored encrypted");
    assert_eq!(app::secrets::decrypt(&stored).as_deref(), Some("glpat-secret"));
    assert!(linked.forge_webhook_at.is_some(), "VisualCI added the webhook");

    let hook =
        api.sent().into_iter().find(|r| r.method() == "POST" && r.url().ends_with("/hooks")).expect("the hook added");
    let body: serde_json::Value = hook.json().unwrap();
    assert_eq!(body["url"], format!("https://api.visualci.test/webhooks/gitlab/{}", linked.pid));
    assert_eq!(body["token"].as_str(), app::secrets::webhook_secret(&linked.pid).as_deref());
    assert_eq!(hook.header("authorization"), Some("Bearer glpat-secret"));
    Ok(())
}

#[laravel::test(app = with_key)]
async fn a_url_on_an_instance_the_organization_didnt_add_is_unknown(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let e = link_repository(web, &ada, "https://git.other.example/acme/web", Some("t"), false).await.unwrap_err();
    assert!(e.to_string().contains("isn't a repository URL VisualCI knows"), "{e}");
    Ok(())
}

/// `web` linked to acme/web on the instance with a token.
async fn linked_web() -> laravel::Result<Project> {
    let (_, web) = ada_and_web().await?;
    let (id, token) = (web.id, app::secrets::encrypt("glpat-secret").unwrap());
    db::query!(
        "UPDATE projects SET forge = 'gitlab', repository_url = 'https://gitlab.example.com/acme/web', \
           forge_installation = 'token', forge_token_enc = {token} WHERE id = {id}"
    )
    .update()
    .await?;
    Project::find_or_fail(id).await
}

fn merged(web_url: &str) -> serde_json::Value {
    json!({
        "project": { "id": 5, "web_url": web_url },
        "object_attributes": { "action": "merge", "source_branch": "feature", "target_branch": "main",
            "merge_commit_sha": "m1", "source_project_id": 5, "target_project_id": 5 },
    })
}

#[laravel::test(app = with_key)]
async fn a_delivery_acts_on_its_own_project(app: Application) -> laravel::Result<()> {
    let web = linked_web().await?;
    let secret = app::secrets::webhook_secret(&web.pid).unwrap();
    let path = format!("/webhooks/gitlab/{}", web.pid);
    app.post(&path)
        .header("x-gitlab-event", "Merge Request Hook")
        .header("x-gitlab-token", &secret)
        .json(merged("https://gitlab.example.com/acme/web"))
        .await
        .assert_ok()
        .assert_json_path("dispatched", 1);
    let web = Project::find_or_fail(web.id).await?;
    assert!(web.forge_webhook_at.is_some(), "a delivery shows the hook works");
    Ok(())
}

#[laravel::test(app = with_key)]
async fn a_delivery_without_the_projects_secret_or_for_another_repository_is_refused(
    app: Application,
) -> laravel::Result<()> {
    let web = linked_web().await?;
    let secret = app::secrets::webhook_secret(&web.pid).unwrap();
    let path = format!("/webhooks/gitlab/{}", web.pid);
    for (token, repo) in [
        ("vciwh_wrong", "https://gitlab.example.com/acme/web"),
        ("", "https://gitlab.example.com/acme/web"),
        (secret.as_str(), "https://gitlab.example.com/acme/other"),
    ] {
        app.post(&path)
            .header("x-gitlab-event", "Merge Request Hook")
            .header("x-gitlab-token", token)
            .json(merged(repo))
            .await
            .assert_status(401);
    }
    app.post(format!("/webhooks/gitlab/{}", laravel::str::uuid7()))
        .header("x-gitlab-event", "Merge Request Hook")
        .header("x-gitlab-token", &secret)
        .json(merged("https://gitlab.example.com/acme/web"))
        .await
        .assert_status(401);
    let web = Project::find_or_fail(web.id).await?;
    assert!(web.forge_webhook_at.is_none());
    Ok(())
}

#[laravel::test(app = with_key)]
async fn admins_see_the_webhooks_url_and_secret(app: Application) -> laravel::Result<()> {
    let web = linked_web().await?;
    let ada = User::first_where(User::email.eq("ada@example.com")).await?.unwrap();
    let shown = app
        .get("/api/ui/orgs/acme/projects/web/gitlab-webhook")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .await;
    shown.assert_ok();
    assert_eq!(shown.json()["gitlab_webhook"]["url"], format!("https://api.visualci.test/webhooks/gitlab/{}", web.pid));
    assert_eq!(shown.json()["gitlab_webhook"]["secret"].as_str(), app::secrets::webhook_secret(&web.pid).as_deref());
    let listed =
        app.get("/api/ui/orgs/acme/gitlab-instances").acting_as(&ada).header("sec-fetch-site", "same-origin").await;
    listed.assert_ok().assert_json_path("gitlab_instances.0.base_url", "https://gitlab.example.com");
    Ok(())
}
