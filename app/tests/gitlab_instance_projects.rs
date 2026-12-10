//! A project on an organization's own GitLab (sc-12318): it links with an access token its admin pastes, sealed and
//! never shown again (its settings give only the expiry date); a token GitLab says is revoked, lacks `api` or carries
//! more scopes than VisualCI needs is refused; statuses then go to that GitLab with that token; and removing the GitLab
//! unlinks its projects.

use crate::github_key::app_key;
use app::forge::link::link_repository;
use app::models::{Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

const BASE: &str = "https://gitlab.example.com";
const URL: &str = "https://gitlab.example.com/acme/web";
const TOKEN: &str = "glpat-acme-web-token";

fn forges() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_GITHUB_APP_ID", "1")
        .with_env("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key())
        .with_env("VISUALCI_GITLAB_BOT_TOKEN", "bot-token")
        .create()
}

/// Ada, admin of `acme` and its project `web`, signed in on acme's GitLab (user 77), which acme added.
async fn ada_and_web() -> laravel::Result<(User, Project)> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    let web = fixtures::project(&org, "web").await?;
    let (id, org_id, secret) = (ada.id, org.id, laravel::crypt::encrypt_string("app-secret").unwrap());
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'gitlab', {BASE}, '77', 'ada', now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO gitlab_instances (pid, organization_id, base_url, client_id, client_secret_enc) \
         VALUES (gen_random_uuid(), {org_id}, {BASE}, 'app-id', {secret})"
    )
    .insert()
    .await?;
    Ok((ada, web))
}

/// Acme's GitLab: the token (with `scopes`) reaches acme/web as a Maintainer, and Ada maintains it.
fn instance(scopes: serde_json::Value) -> client::HttpFake {
    client::fake()
        .with(
            "gitlab.example.com/api/v4/personal_access_tokens/self",
            json!({ "active": true, "revoked": false, "scopes": scopes, "expires_at": "2027-06-01" }),
        )
        .with("gitlab.example.com/api/v4/projects/acme%2Fweb/members/all/77", json!({ "access_level": 40 }))
        .with(
            "gitlab.example.com/api/v4/projects/acme%2Fweb",
            json!({ "id": 5, "visibility": "internal", "permissions": { "project_access": { "access_level": 40 } } }),
        )
}

#[laravel::test(app = forges)]
async fn a_project_on_the_organizations_gitlab_links_with_its_token(app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let gitlab = instance(json!(["api"]));
    let linked = link_repository(web, &ada, URL, Some(&format!(" {TOKEN} ")), false).await?;
    assert_eq!(linked.forge.as_deref(), Some("gitlab"));
    assert_eq!(linked.forge_installation.as_deref(), Some("token"));
    assert_eq!(linked.repository_id.as_deref(), Some("5"));
    assert!(!linked.public, "an internal GitLab project's project is private (sc-12351)");
    let sealed = linked.forge_token_enc.clone().expect("the token, sealed");
    assert!(!sealed.contains(TOKEN));
    assert_eq!(laravel::crypt::decrypt_string(&sealed).ok().as_deref(), Some(TOKEN));
    assert!(
        gitlab.sent().iter().all(|r| r.url().starts_with(BASE)),
        "everything went to acme's GitLab, nothing to gitlab.com"
    );

    // VisualCI reaches it with that token, as statuses and the webhook do
    let access = app::forge::gitlab_access::access(&linked).expect("reached");
    assert_eq!((access.base.as_str(), access.token.as_str(), access.bot), (BASE, TOKEN, false));

    // Its settings say when the token expires, and never the token
    let settings = app.get("/api/ui/orgs/acme/projects/web").acting_as(&ada).await.assert_ok().text().to_string();
    assert!(settings.contains("\"forge_token_expires_on\":\"2027-06-01\""), "{settings}");
    assert!(!settings.contains(TOKEN) && !settings.contains(&sealed), "the token never leaves the server");
    Ok(())
}

#[laravel::test(app = forges)]
async fn a_token_that_isnt_right_for_the_job_is_refused(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    for (scopes, says) in [
        (json!(["api", "sudo"]), "scopes VisualCI doesn't need (sudo)"),
        (json!(["api", "write_repository", "admin_mode"]), "(write_repository, admin_mode)"),
        (json!(["read_api"]), "needs the api scope"),
    ] {
        let _gitlab = instance(scopes);
        let e = link_repository(web.clone(), &ada, URL, Some(TOKEN), false).await.unwrap_err();
        assert!(e.to_string().contains(says), "{e}");
    }
    let _gitlab = instance(json!(["api"]));
    let e = link_repository(web.clone(), &ada, URL, None, false).await.unwrap_err();
    assert!(e.to_string().contains("add an access token for acme/web"), "{e}");

    let _revoked = client::fake().with(
        "gitlab.example.com/api/v4/personal_access_tokens/self",
        json!({ "active": false, "revoked": true, "scopes": ["api"] }),
    );
    let e = link_repository(web.clone(), &ada, URL, Some(TOKEN), false).await.unwrap_err();
    assert!(e.to_string().contains("revoked or expired"), "{e}");

    assert_eq!(Project::find_or_fail(web.id).await?.forge_installation, None, "nothing linked");
    Ok(())
}

#[laravel::test(app = forges)]
async fn a_gitlab_the_organization_didnt_add_is_unknown(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let _gitlab = instance(json!(["api"]));
    let e = link_repository(web, &ada, "https://git.other.example/acme/web", Some(TOKEN), false).await.unwrap_err();
    assert!(e.to_string().contains("isn't a repository URL VisualCI knows"), "{e}");
    Ok(())
}

#[laravel::test(app = forges)]
async fn removing_the_gitlab_unlinks_its_projects(app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let _gitlab = instance(json!(["api"]));
    let id = link_repository(web, &ada, URL, Some(TOKEN), false).await?.id;
    let instance_id: Option<String> =
        db::query!("SELECT pid::text FROM gitlab_instances WHERE base_url = {BASE}").scalar().await?;
    app.delete(format!("/api/ui/orgs/acme/gitlab-instances/{}", instance_id.unwrap()))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_ok();
    let project = Project::find_or_fail(id).await?;
    assert_eq!(project.forge_installation, None);
    assert_eq!(project.forge_token_enc, None, "its token forgotten");
    assert!(app::forge::gitlab_access::access(&project).is_none());
    Ok(())
}

#[laravel::test(app = forges)]
async fn the_admins_hear_before_a_projects_token_expires(_app: Application) -> laravel::Result<()> {
    use app::forge::gitlab_access::warn_expiring;
    let (ada, web) = ada_and_web().await?;
    let _gitlab = instance(json!(["api"]));
    let id = link_repository(web, &ada, URL, Some(TOKEN), false).await?.id;

    // 2027-06-01 is months away: nothing yet
    assert_eq!(warn_expiring().await?, 0);
    db::query!("UPDATE projects SET forge_token_expires_on = current_date + 10 WHERE id = {id}").update().await?;
    assert_eq!(warn_expiring().await?, 1, "ten days out: the first warning");
    assert_eq!(warn_expiring().await?, 0, "once");
    db::query!("UPDATE projects SET forge_token_expires_on = current_date + 1 WHERE id = {id}").update().await?;
    db::query!("UPDATE projects SET forge_token_warned_on = current_date - 9 WHERE id = {id}").update().await?;
    assert_eq!(warn_expiring().await?, 1, "the day before: the last");
    assert_eq!(warn_expiring().await?, 0);
    let told: Option<i64> =
        db::query!("SELECT count(*) FROM emails WHERE kind = 'forge_token_expiring'").scalar().await?;
    assert_eq!(told, Some(2), "to acme's admins");
    Ok(())
}

/// acme/web linked with its token, and Bob (GitLab user 88 there) a member of acme through it. Returns the project's
/// ID and Bob's.
async fn linked_with_bob() -> laravel::Result<(i64, i64)> {
    let (ada, web) = ada_and_web().await?;
    let id = {
        let _gitlab = instance(json!(["api"]));
        link_repository(web, &ada, URL, Some(TOKEN), false).await?.id
    };
    let bob = create!(User { pid: laravel::str::uuid7(), name: "Bob", email: "bob@example.com", staff: false }).await?;
    let (bob_id, org) = (bob.id, Project::find_or_fail(id).await?.organization_id);
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({bob_id}, 'gitlab', {BASE}, '88', 'bob', now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, synced_at, created_at, updated_at) \
         VALUES ({org}, {bob_id}, 'member', 'gitlab', now(), now(), now())"
    )
    .insert()
    .await?;
    Ok((id, bob_id))
}

/// Acme's GitLab, as the project's token (its bot user, 500) sees acme/web (5): these members, no merges.
fn members(list: serde_json::Value) -> client::HttpFake {
    client::fake()
        .with("gitlab.example.com/api/v4/user", json!({ "id": 500, "username": "project_5_bot" }))
        .with("gitlab.example.com/api/v4/projects/5/members/all*", list)
        .with("gitlab.example.com/api/v4/projects/5/merge_requests*", json!([]))
        .prevent_stray_requests()
}

async fn role_of(user_id: i64) -> laravel::Result<Option<String>> {
    let rows = db::query!("SELECT role FROM memberships WHERE user_id = {user_id}").select().await?;
    rows.first().map(|r| r.try_get("role")).transpose()
}

#[laravel::test(app = forges)]
async fn the_hourly_run_follows_an_instance_projects_members(_app: Application) -> laravel::Result<()> {
    use app::forge::gitlab_sync::sync_instances;
    let (id, bob) = linked_with_bob().await?;
    {
        let _gitlab = members(json!([{ "id": 500, "access_level": 40 }, { "id": 77, "access_level": 40 },
                                     { "id": 88, "access_level": 20 }]));
        let synced = sync_instances().await?;
        assert_eq!((synced.unlinked, synced.people), (0, 2), "{synced:?}");
    }
    assert_eq!(role_of(bob).await?.as_deref(), Some("read"), "Bob is a Reporter there now");
    {
        let _gitlab = members(json!([{ "id": 500, "access_level": 40 }, { "id": 77, "access_level": 40 }]));
        sync_instances().await?;
    }
    assert_eq!(role_of(bob).await?, None, "Bob left the project there: his role through it goes");
    // The token dropped to Reporter: it can't post statuses, so the project is unlinked
    {
        let _gitlab = members(json!([{ "id": 500, "access_level": 20 }, { "id": 77, "access_level": 40 }]));
        assert_eq!(sync_instances().await?.unlinked, 1);
    }
    assert_eq!(Project::find_or_fail(id).await?.forge_installation, None);
    Ok(())
}

#[laravel::test(app = forges)]
async fn an_instance_that_doesnt_answer_changes_nothing(_app: Application) -> laravel::Result<()> {
    use app::forge::gitlab_sync::sync_instances;
    let (id, bob) = linked_with_bob().await?;
    let _gitlab = client::fake()
        .with("gitlab.example.com/api/v4/user", json!({ "id": 500 }))
        .with(
            "gitlab.example.com/api/v4/projects/5/members/all*",
            client::response().status(502).json(json!({ "message": "502 Bad Gateway" })),
        )
        .prevent_stray_requests();
    let synced = sync_instances().await.expect("the customer's GitLab failing isn't VisualCI's error");
    assert_eq!(synced.unlinked, 0);
    assert_eq!(role_of(bob).await?.as_deref(), Some("member"), "nobody's access changes");
    assert_eq!(Project::find_or_fail(id).await?.forge_installation.as_deref(), Some("token"));
    Ok(())
}

#[laravel::test(app = forges)]
async fn add_a_gitlab_project_links_one_on_the_organizations_gitlab_with_its_token(
    app: Application,
) -> laravel::Result<()> {
    let (ada, _) = ada_and_web().await?;
    let _gitlab = instance(json!(["api"]));
    let add = |body: serde_json::Value| {
        app.post("/api/ui/orgs/acme/gitlab-projects").acting_as(&ada).header("sec-fetch-site", "same-origin").json(body)
    };
    let asked = add(json!({ "url": format!("{URL}/-/merge_requests/3") })).await;
    asked.assert_status(400);
    assert!(asked.text().contains(app::forge::gitlab_add::NEEDS_TOKEN), "{}", asked.text());

    let added = add(json!({ "url": URL, "token": TOKEN })).await;
    added.assert_ok().assert_json_path("state", "linked");
    let slug = added.json()["project"].as_str().unwrap().to_string();
    let project = Project::first_where(Project::slug.eq(slug.as_str())).await?.expect("the new project");
    assert_eq!(project.forge_installation.as_deref(), Some("token"));
    assert_eq!(project.repository_url.as_deref(), Some(URL));

    // A refused token takes the new project with it
    let _sudo = instance(json!(["api", "sudo"]));
    let before: Option<i64> = db::query!("SELECT count(*) FROM projects").scalar().await?;
    add(json!({ "url": "https://gitlab.example.com/acme/docs", "token": TOKEN })).await.assert_status(400);
    let after: Option<i64> = db::query!("SELECT count(*) FROM projects").scalar().await?;
    assert_eq!(before, after);
    Ok(())
}
