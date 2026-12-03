//! Setting up the GitHub App (sc-9027): installations recorded from sign-ins and webhooks, the Setup URL, and an
//! installation mapped to an organization with a project for each repository the person can maintain.

use app::forge::Installation;
use app::forge::installations::{self, remember};
use app::models::{Organization, User};
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use sha2::Sha256;

const SECRET: &str = "github-webhook-test";

/// A GitHub App key made once per run (base64 of its PEM).
fn app_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        use base64::Engine;
        use rsa::pkcs1::EncodeRsaPrivateKey;
        let key = rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048).expect("a key");
        let pem = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("its PEM");
        base64::engine::general_purpose::STANDARD.encode(pem.as_bytes())
    })
}

fn github() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITHUB_WEBHOOK_SECRET", SECRET),
            ("VISUALCI_GITHUB_APP_ID", "1"),
            ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key()),
        ])
        .create()
}

fn github_app() -> app::config::GithubApp {
    app::config::GithubApp {
        app_id: Some("1".into()),
        private_key_base64: Some(app_key().into()),
        webhook_secret: None,
    }
}

async fn deliver(app: &Application, kind: &str, event: serde_json::Value) -> laravel::testing::TestResponse {
    let body = event.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    let signature = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    app.post("/webhooks/github")
        .header("x-github-event", kind)
        .header("x-github-delivery", "d-1")
        .header("x-hub-signature-256", signature)
        .header("content-type", "application/json")
        .body(body)
        .await
}

/// Ada, GitHub account 1001 (`ada`), with her own organization `ada`, as signing up makes it.
async fn ada() -> laravel::Result<(User, Organization)> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let org = Organization::create_personal(&ada).await?;
    Ok((ada, org))
}

fn installation(id: &str, account_id: &str, login: &str, kind: &str) -> Installation {
    Installation {
        id: id.into(),
        account_id: account_id.into(),
        account_login: login.into(),
        account_type: kind.into(),
    }
}

/// GitHub's answers for installation 7 on `owner`, granted `owner/web` (Ada maintains it) and `owner/docs` (she
/// can only write).
fn granted(owner: &str) -> client::HttpFake {
    client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/app/installations/7", json!({ "id": 7 }))
        .with(
            "api.github.com/installation/repositories*",
            json!({ "repositories": [
                { "full_name": format!("{owner}/web"), "id": 42 },
                { "full_name": format!("{owner}/docs"), "id": 43 },
            ] }),
        )
        .with(&format!("api.github.com/orgs/{owner}"), json!({ "login": owner, "name": "Acme Inc" }))
        .with(&format!("api.github.com/orgs/{owner}/memberships/ada"), json!({ "state": "active", "role": "admin" }))
        .with("api.github.com/user/1001", json!({ "id": 1001, "login": "ada" }))
        .with(&format!("api.github.com/repos/{owner}/web/installation"), json!({ "id": 7 }))
        .with(&format!("api.github.com/repos/{owner}/docs/installation"), json!({ "id": 7 }))
        .with(&format!("api.github.com/repos/{owner}/web/collaborators/ada"), client::response().status(204))
        .with(&format!("api.github.com/repos/{owner}/docs/collaborators/ada"), client::response().status(204))
        .with(
            &format!("api.github.com/repos/{owner}/web/collaborators/ada/permission"),
            json!({ "role_name": "maintain" }),
        )
        .with(
            &format!("api.github.com/repos/{owner}/docs/collaborators/ada/permission"),
            json!({ "role_name": "write" }),
        )
        .with("api.github.com/repositories/42", json!({ "full_name": format!("{owner}/web") }))
        .with(&format!("api.github.com/repos/{owner}/web"), json!({ "id": 42, "private": true, "license": null }))
}

async fn projects(org_id: i64) -> laravel::Result<Vec<(String, Option<String>, Option<String>)>> {
    let rows = db::query!(
        "SELECT slug, repository_url, forge_installation FROM projects WHERE organization_id = {org_id} ORDER BY slug"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| Ok((r.try_get("slug")?, r.try_get("repository_url")?, r.try_get("forge_installation")?)))
        .collect()
}

#[laravel::test(app = github)]
async fn installed_on_her_own_account_it_fills_her_organization(_app: Application) -> laravel::Result<()> {
    let (ada, org) = ada().await?;
    assert!(projects(org.id).await?.is_empty(), "signing up makes no Default project");
    remember(ada.id, &[installation("7", "1001", "ada", "User")]).await?;
    let _github = granted("ada");

    let done = installations::set_up(&github_app(), &ada, "7").await?;
    assert_eq!(done.organization, org.slug);
    assert!(!done.organization_created);
    assert_eq!(done.linked.len(), 1, "{done:?}");
    assert_eq!((done.linked[0].project.as_str(), done.linked[0].repository.as_str()), ("web", "ada/web"));
    assert_eq!(done.skipped.len(), 1);
    assert_eq!(done.skipped[0].repository, "ada/docs");
    assert!(done.skipped[0].reason.contains("you're write"), "{}", done.skipped[0].reason);
    assert_eq!(
        projects(org.id).await?,
        vec![("web".into(), Some("https://github.com/ada/web".into()), Some("7".into()))]
    );
    let state = app::auth::setup::state(org.id, Some(ada.pid)).await?;
    assert_eq!(state["next"], "add_to_ci", "{state}");
    assert_eq!(state["installations"][0]["organization"], org.slug.as_str());
    assert_eq!(state["github"][0]["result"]["skipped"][0]["repository"], "ada/docs");

    // Again: nothing new, the project already there
    let again = installations::set_up(&github_app(), &ada, "7").await?;
    assert!(again.linked.is_empty());
    assert_eq!(again.already.len(), 1);
    assert_eq!(projects(org.id).await?.len(), 1);
    Ok(())
}

#[laravel::test(app = github)]
async fn installed_on_a_github_organization_it_makes_one_named_after_it(_app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "Acme", "Organization")]).await?;
    let _github = granted("Acme");

    let done = installations::set_up(&github_app(), &ada, "7").await?;
    assert_eq!(done.organization, "acme");
    assert!(done.organization_created);
    assert_eq!(done.note, None);
    let org = Organization::query().filter(Organization::slug.eq("acme")).first().await?.expect("acme");
    assert_eq!(org.name, "Acme Inc");
    let (org_id, ada_id) = (org.id, ada.id);
    let role: Option<String> =
        db::query!("SELECT role FROM memberships WHERE organization_id = {org_id} AND user_id = {ada_id}")
            .scalar()
            .await?;
    assert_eq!(role.as_deref(), Some("admin"));
    assert_eq!(projects(org.id).await?.len(), 1);
    Ok(())
}

#[laravel::test(app = github)]
async fn a_taken_slug_becomes_login_github_with_a_note(_app: Application) -> laravel::Result<()> {
    app::testing::fixtures::organization("acme").await?;
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")]).await?;
    let _github = granted("acme");
    let done = installations::set_up(&github_app(), &ada, "7").await?;
    assert_eq!(done.organization, "acme-github");
    assert!(done.note.as_deref().is_some_and(|n| n.contains("acme-github")), "{:?}", done.note);
    Ok(())
}

#[laravel::test(app = github)]
async fn a_member_who_is_not_an_owner_cannot_claim_a_github_organization(_app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")]).await?;
    let _github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/user/1001", json!({ "id": 1001, "login": "ada" }))
        .with("api.github.com/orgs/acme/memberships/ada", json!({ "state": "active", "role": "member" }));
    let err = installations::set_up(&github_app(), &ada, "7").await.expect_err("only a member");
    assert_eq!(err.status().as_u16(), 403);
    assert!(err.to_string().contains("only an owner of acme"), "{err}");
    assert!(Organization::query().filter(Organization::slug.eq("acme")).first().await?.is_none(), "nothing made");
    let mapped: Option<Option<i64>> =
        db::query!("SELECT organization_id FROM github_installations WHERE installation_id = '7'").scalar().await?;
    assert_eq!(mapped, Some(None), "nothing mapped");

    // Whoever installed it may, owner or not
    db::query!("UPDATE github_installations SET installed_by = '1001' WHERE installation_id = '7'").update().await?;
    let _github = granted("acme");
    assert_eq!(installations::set_up(&github_app(), &ada, "7").await?.organization, "acme");
    Ok(())
}

#[laravel::test(app = github)]
async fn nobody_claims_another_persons_account(_app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "9009", "torvalds", "User")]).await?;
    let err = installations::set_up(&github_app(), &ada, "7").await.expect_err("his account");
    assert_eq!(err.status().as_u16(), 403);
    assert!(Organization::query().filter(Organization::slug.eq("torvalds")).first().await?.is_none());
    Ok(())
}

#[laravel::test(app = github)]
async fn someone_else_cannot_set_up_an_installation_they_cannot_reach(_app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")]).await?;
    let bob = create!(User { pid: laravel::str::uuid7(), name: "Bob", email: "bob@example.com", staff: false }).await?;
    let err = installations::set_up(&github_app(), &bob, "7").await.expect_err("not his");
    assert_eq!(err.status().as_u16(), 404);
    Ok(())
}

#[laravel::test(app = github)]
async fn the_setup_url_signs_in_refreshes_once_and_lands_on_the_organization(app: Application) -> laravel::Result<()> {
    // Signed out: off to sign in, and back here after, with GitHub's state
    let r = app.get("/github/setup?installation_id=7&setup_action=install&state=abc123").await;
    r.assert_status(302).assert_header(
        "location",
        "/auth/github?return_to=%2Fgithub%2Fsetup%3Finstallation_id%3D7%26state%3Dabc123%26refreshed%3D1",
    );
    let (ada, org) = ada().await?;
    // Signed in, but her list doesn't have it: one more sign-in refreshes it
    let r = app.get("/github/setup?installation_id=7").acting_as(&ada).await;
    r.assert_status(302);
    let r = app.get("/github/setup?installation_id=7&refreshed=1").acting_as(&ada).await;
    r.assert_ok().assert_see("isn't yours");

    remember(ada.id, &[installation("7", "1001", "ada", "User")]).await?;
    let _github = granted("ada");
    // Without the state this browser's install sent (a link from another site): nothing set up, the offer instead
    let r = app.get("/github/setup?installation_id=7&state=forged").acting_as(&ada).await;
    r.assert_status(302).assert_header("location", &format!("/{}?setup=install_github_app", org.slug));
    assert!(projects(org.id).await?.is_empty());

    // The install this browser started: set up, landing on the next step
    let install = app.get("/github/install").acting_as(&ada).await;
    install.assert_status(302);
    let to = install.header("location").expect("to GitHub").to_string();
    assert!(to.starts_with("https://github.com/apps/visualci-com/installations/new?state="), "{to}");
    let state = to.rsplit('=').next().unwrap().to_string();
    let r = app
        .get(format!("/github/setup?installation_id=7&state={state}"))
        .acting_as(&ada)
        .with_cookies_from(&install)
        .await;
    r.assert_status(302).assert_header("location", &format!("/{}?setup=add_to_ci&installation=7", org.slug));
    // No installation ID: an owner still has to approve it
    app.get("/github/setup?setup_action=request").acting_as(&ada).await.assert_ok().assert_see("Waiting for GitHub");
    Ok(())
}

#[laravel::test(app = github)]
async fn the_checklist_offer_sets_it_up_over_the_api(app: Application) -> laravel::Result<()> {
    let (ada, org) = ada().await?;
    remember(ada.id, &[installation("7", "1001", "ada", "User")]).await?;
    let state = app::auth::setup::state(org.id, Some(ada.pid)).await?;
    assert_eq!(state["installations"][0]["installation_id"], "7");
    assert_eq!(state["installations"][0]["organization"], serde_json::Value::Null, "an offer: not set up yet");
    let _github = granted("ada");
    app.post("/api/ui/installations/7/setup")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .header("accept", "application/json")
        .json(json!({}))
        .await
        .assert_ok()
        .assert_json_path("organization", org.slug.as_str())
        .assert_json_path("landing", format!("/{}?setup=add_to_ci&installation=7", org.slug).as_str());
    Ok(())
}

#[laravel::test(app = github)]
async fn webhooks_record_installations_and_add_repositories(app: Application) -> laravel::Result<()> {
    let (ada, org) = ada().await?;
    let _github = granted("ada");
    let account = json!({ "id": 1001, "login": "ada", "type": "User" });
    deliver(
        &app,
        "installation",
        json!({ "action": "created", "installation": { "id": 7, "account": account }, "sender": { "id": 1001 },
                "repositories": [] }),
    )
    .await
    .assert_ok();
    assert!(installations::reachable(ada.id, "7").await?, "the installer can set it up before signing in again");

    // Not set up yet: an added repository makes no project
    let added = json!({ "action": "added", "installation": { "id": 7, "account": account }, "sender": { "id": 1001 },
                        "repositories_added": [{ "full_name": "ada/web", "id": 42 }] });
    deliver(&app, "installation_repositories", added.clone()).await.assert_ok();
    assert!(projects(org.id).await?.is_empty());

    let id = org.id;
    db::query!("UPDATE github_installations SET organization_id = {id} WHERE installation_id = '7'").update().await?;
    deliver(&app, "installation_repositories", added).await.assert_ok();
    assert_eq!(projects(org.id).await?.len(), 1, "added to a set-up installation: a project");

    deliver(&app, "installation", json!({ "action": "suspend", "installation": { "id": 7, "account": account } }))
        .await
        .assert_ok();
    let suspended: Option<bool> =
        db::query!("SELECT suspended_at IS NOT NULL FROM github_installations WHERE installation_id = '7'")
            .scalar()
            .await?;
    assert_eq!(suspended, Some(true));
    deliver(&app, "installation", json!({ "action": "deleted", "installation": { "id": 7, "account": account } }))
        .await
        .assert_ok();
    assert!(!installations::reachable(ada.id, "7").await?);
    let mapped: Option<i64> =
        db::query!("SELECT organization_id FROM github_installations WHERE installation_id = '7'").scalar().await?;
    assert_eq!(mapped, Some(org.id), "kept, so installing it again finds the organization");
    Ok(())
}

#[test]
fn project_slugs_come_from_repository_names() {
    assert_eq!(installations::project_slug("My.Repo_2"), "my-repo-2");
    assert_eq!(installations::project_slug("billing"), "billing-project");
}
