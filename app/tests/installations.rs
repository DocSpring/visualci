//! Setting up the GitHub App (sc-9027): installations recorded from sign-ins and webhooks, the Setup URL, an
//! installation mapped to an organization with no projects, and the repository picker, whose queued job makes the
//! repositories people choose into projects. An organization with 300 repositories sets up in a few GitHub calls.

use crate::github_key::app_key;
use app::forge::installations::{self, remember};
use app::forge::{Installation, Permission, Reachable, Repository};
use app::models::{Organization, User};
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use sha2::Sha256;

const SECRET: &str = "github-webhook-test";

pub(crate) fn github() -> Application {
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

pub(crate) async fn deliver(app: &Application, kind: &str, event: serde_json::Value) -> laravel::testing::TestResponse {
    let body = event.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    let signature = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    app.post("/webhooks/github")
        .header("x-github-event", kind)
        .header("x-github-delivery", laravel::str::uuid7().to_string())
        .header("x-hub-signature-256", signature)
        .header("content-type", "application/json")
        .body(body)
        .await
}

/// Ada, GitHub account 1001 (`ada`), with her own organization `ada`, as signing up makes it.
pub(crate) async fn ada() -> laravel::Result<(User, Organization)> {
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
        repository_selection: None,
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
        .with(
            "api.github.com/repositories/42",
            json!({ "id": 42, "full_name": format!("{owner}/web"), "private": true, "license": null }),
        )
        .with(&format!("api.github.com/repos/{owner}/web"), json!({ "id": 42, "private": true, "license": null }))
}

/// What a sign-in lists: `repositories` (`owner/name`, GitHub ID, permission) reachable through installation 7.
fn reach(repositories: &[(&str, &str, Permission)]) -> Vec<Reachable> {
    repositories
        .iter()
        .map(|(name, id, permission)| Reachable {
            installation_id: "7".into(),
            repository: Repository::parse(name).expect("a repository").with_id(Some((*id).to_string())),
            permission: *permission,
            private: true,
            archived: false,
        })
        .collect()
}

pub(crate) fn ui(
    app: &Application,
    user: &User,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> laravel::testing::TestRequest {
    let r = if method == "POST" { app.post(path) } else { app.get(path) };
    let r = r.acting_as(user).header("sec-fetch-site", "same-origin").header("accept", "application/json");
    match body {
        Some(b) => r.json(b),
        None => r,
    }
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
async fn installed_on_her_own_account_it_maps_to_her_organization_and_she_picks(
    app: Application,
) -> laravel::Result<()> {
    let (ada, org) = ada().await?;
    assert!(projects(org.id).await?.is_empty(), "signing up makes no Default project");
    let listed = reach(&[("ada/web", "42", Permission::Maintain), ("ada/docs", "43", Permission::Write)]);
    remember(ada.id, &[installation("7", "1001", "ada", "User")], &listed).await?;
    let _github = granted("ada");

    let done = installations::set_up(&github_app(), &ada, "7").await?;
    assert_eq!(done.organization, org.slug);
    assert!(!done.organization_created);
    assert!(projects(org.id).await?.is_empty(), "setting up makes no projects: she picks them");
    let state = app::auth::setup::state(org.id, Some(ada.pid)).await?;
    assert_eq!(state["next"], "connect_agent", "{state}");
    assert_eq!(state["installations"][0]["organization"], org.slug.as_str());

    // The picker: both repositories, only the one she maintains can be added
    let path = format!("/api/ui/orgs/{}/repositories", org.slug);
    let page = ui(&app, &ada, "GET", &path, None).await;
    page.assert_ok().assert_json_path("total", 2);
    let page = page.json().clone();
    assert_eq!(page["repositories"][0]["full_name"], "ada/docs");
    assert_eq!(page["repositories"][0]["can_add"], false);
    assert_eq!(page["repositories"][1]["full_name"], "ada/web");
    assert_eq!(page["repositories"][1]["can_add"], true);
    ui(&app, &ada, "POST", &path, Some(json!({ "repository_ids": ["43"] })))
        .await
        .assert_status(422)
        .assert_see("you have write access");

    // Picking web: the job (run at once in tests) makes it a project
    let pick = ui(&app, &ada, "POST", &path, Some(json!({ "repository_ids": ["42"] }))).await;
    pick.assert_ok();
    let id = pick.json()["id"].as_i64().expect("the pick's id");
    let progress = ui(&app, &ada, "GET", &format!("/api/ui/orgs/{}/repository-imports/{id}", org.slug), None).await;
    progress.assert_ok().assert_json_path("finished", true).assert_json_path("linked.0.project", "web");
    assert_eq!(
        projects(org.id).await?,
        vec![("web".into(), Some("https://github.com/ada/web".into()), Some("7".into()))]
    );
    let page = ui(&app, &ada, "GET", &path, None).await.json().clone();
    assert_eq!(page["repositories"][1]["project"], "web", "marked as already a project");
    assert_eq!(page["repositories"][1]["can_add"], false);
    ui(&app, &ada, "POST", &path, Some(json!({ "repository_ids": ["42"] })))
        .await
        .assert_status(422)
        .assert_see("already projects");
    Ok(())
}

#[laravel::test(app = github)]
async fn installed_on_a_github_organization_it_makes_one_named_after_it(_app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "Acme", "Organization")], &[]).await?;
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
    assert!(projects(org.id).await?.is_empty(), "no projects until she picks them");
    Ok(())
}

#[laravel::test(app = github)]
async fn a_taken_slug_becomes_login_github_with_a_note(_app: Application) -> laravel::Result<()> {
    app::testing::fixtures::organization("acme").await?;
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")], &[]).await?;
    let _github = granted("acme");
    let done = installations::set_up(&github_app(), &ada, "7").await?;
    assert_eq!(done.organization, "acme-github");
    assert!(done.note.as_deref().is_some_and(|n| n.contains("acme-github")), "{:?}", done.note);
    Ok(())
}

#[laravel::test(app = github)]
async fn a_member_who_is_not_an_owner_cannot_claim_a_github_organization(_app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")], &[]).await?;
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
    remember(ada.id, &[installation("7", "9009", "torvalds", "User")], &[]).await?;
    let err = installations::set_up(&github_app(), &ada, "7").await.expect_err("his account");
    assert_eq!(err.status().as_u16(), 403);
    assert!(Organization::query().filter(Organization::slug.eq("torvalds")).first().await?.is_none());
    Ok(())
}

#[laravel::test(app = github)]
async fn someone_else_cannot_set_up_an_installation_they_cannot_reach(_app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")], &[]).await?;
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

    // Reachable but with no repositories listed (only the `installation` webhook said so): one more sign-in
    remember(ada.id, &[installation("7", "1001", "ada", "User")], &[]).await?;
    let r = app.get("/github/setup?installation_id=7&state=abc123").acting_as(&ada).await;
    r.assert_status(302).assert_header(
        "location",
        "/auth/github?return_to=%2Fgithub%2Fsetup%3Finstallation_id%3D7%26state%3Dabc123%26refreshed%3D1",
    );
    remember(ada.id, &[installation("7", "1001", "ada", "User")], &reach(&[("ada/web", "42", Permission::Admin)]))
        .await?;
    let _github = granted("ada");
    // Without the state this browser's install sent (a link from another site): nothing set up, the offer instead
    let r = app.get("/github/setup?installation_id=7&state=forged").acting_as(&ada).await;
    r.assert_status(302).assert_header("location", &format!("/{}?setup=install_github_app", org.slug));
    assert!(projects(org.id).await?.is_empty());

    // Installing on another account always goes to GitHub, with the state this browser's install sends
    let another = app.get("/github/install/another").acting_as(&ada).await;
    another.assert_status(302);
    let to = another.header("location").expect("to GitHub").to_string();
    assert!(to.starts_with("https://github.com/apps/visualci-com/installations/new?state="), "{to}");

    // Ada's account already has the App, not set up yet: /github/install sets it up instead of sending her to GitHub,
    // whose install page would only show its settings behind a password prompt
    let install = app.get("/github/install").acting_as(&ada).await;
    install.assert_status(302);
    let to = install.header("location").expect("to the set-up").to_string();
    assert!(to.starts_with("/github/setup?installation_id=7&state="), "{to}");
    let r = app.get(&to).acting_as(&ada).with_cookies_from(&install).await;
    r.assert_status(302).assert_header("location", &format!("/{}/repositories?installation=7", org.slug));
    assert!(projects(org.id).await?.is_empty(), "the picker comes next: no projects made");
    // Set up: straight to its picker
    let again = app.get("/github/install").acting_as(&ada).await;
    again.assert_status(302).assert_header("location", &format!("/{}/repositories", org.slug));
    // Signed out, nobody is known: GitHub's install page
    let out = app.get("/github/install").await;
    out.assert_status(302);
    assert!(out.header("location").unwrap_or_default().starts_with("https://github.com/apps/"), "signed out");
    // No installation ID: an owner still has to approve it
    app.get("/github/setup?setup_action=request").acting_as(&ada).await.assert_ok().assert_see("Waiting for GitHub");

    // Each way out was recorded once for the stuck alert, named after what she saw
    let ada_id = ada.id;
    let seen = db::query!(
        "SELECT key, summary FROM onboarding_events WHERE kind = 'setup_page' AND subject = 'user:' || {ada_id} \
         ORDER BY key"
    )
    .select()
    .await?;
    let keys: Vec<String> = seen.iter().map(|r| r.try_get("key")).collect::<laravel::Result<_>>()?;
    let expected = ["approval", "error", "org_page", "set_up", "sign_in_again"].map(|k| format!("setup_{k}:{ada_id}"));
    assert_eq!(keys, expected);
    let error: String = seen[1].try_get("summary")?;
    assert!(error.ends_with("(installation 7): saw an error: That installation isn't yours"), "{error}");
    Ok(())
}

#[laravel::test(app = github)]
async fn the_checklist_offer_sets_it_up_over_the_api(app: Application) -> laravel::Result<()> {
    let (ada, org) = ada().await?;
    remember(ada.id, &[installation("7", "1001", "ada", "User")], &[]).await?;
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
        .assert_json_path("landing", format!("/{}/repositories?installation=7", org.slug).as_str());
    Ok(())
}

#[laravel::test(app = github)]
async fn webhooks_record_installations_and_never_make_projects(app: Application) -> laravel::Result<()> {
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
    assert!(projects(org.id).await?.is_empty(), "added to a set-up installation: still people pick");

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

/// An installation that covers only the repositories picked on GitHub's install page says so in the picker, which ticks
/// them (sc-11286): from the sign-in's listing, a later listing that doesn't say keeps it, and a webhook changes it.
#[laravel::test(app = github)]
async fn the_picker_knows_an_installation_covers_a_selection(app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    let mut acme = installation("7", "5005", "acme", "Organization");
    acme.repository_selection = Some("selected".into());
    remember(ada.id, std::slice::from_ref(&acme), &three_hundred()).await?;
    let _github = acme_all("7");
    installations::set_up(&github_app(), &ada, "7").await?;
    let selected = async || {
        let picker = ui(&app, &ada, "GET", "/api/ui/orgs/acme/repositories?installation=7", None).await.json().clone();
        picker["installations"][0]["selected"].clone()
    };
    assert_eq!(selected().await, json!(true));
    // Where its repositories are chosen on GitHub: an organization's App settings
    let picker = ui(&app, &ada, "GET", "/api/ui/orgs/acme/repositories?installation=7", None).await.json().clone();
    assert_eq!(
        picker["installations"][0]["settings_url"],
        "https://github.com/organizations/acme/settings/installations/7"
    );

    acme.repository_selection = None;
    remember(ada.id, std::slice::from_ref(&acme), &three_hundred()).await?;
    assert_eq!(selected().await, json!(true), "a listing that doesn't say keeps what GitHub said before");

    let account = json!({ "id": 5005, "login": "acme", "type": "Organization" });
    let all = json!({ "action": "added", "installation": { "id": 7, "account": account, "repository_selection": "all" },
                      "sender": { "id": 1001 }, "repositories_added": [] });
    deliver(&app, "installation_repositories", all).await.assert_ok();
    assert_eq!(selected().await, json!(false), "changed to all repositories on GitHub");
    Ok(())
}

#[test]
fn project_slugs_come_from_repository_names() {
    assert_eq!(installations::project_slug("My.Repo_2"), "my-repo-2");
    assert_eq!(installations::project_slug("billing"), "billing-project");
}

/// GitHub for installation `id` on Acme ("all repositories"), where Ada maintains `acme/web` (42) and `acme/app` (44).
fn acme_all(id: &str) -> client::HttpFake {
    let number: i64 = id.parse().expect("a numeric installation ID");
    let mut fake = client::fake()
        .with(&format!("api.github.com/app/installations/{id}/access_tokens"), json!({ "token": "t" }))
        .with(&format!("api.github.com/app/installations/{id}"), json!({ "id": number, "repository_selection": "all" }))
        .with("api.github.com/orgs/acme", json!({ "login": "acme", "name": "Acme Inc" }))
        .with("api.github.com/orgs/acme/memberships/ada", json!({ "state": "active", "role": "admin" }))
        .with("api.github.com/user/1001", json!({ "id": 1001, "login": "ada" }));
    for (name, repo_id) in [("web", 42), ("app", 44)] {
        fake = fake
            .with(&format!("api.github.com/repos/acme/{name}/installation"), json!({ "id": number }))
            .with(&format!("api.github.com/repos/acme/{name}/collaborators/ada"), client::response().status(204))
            .with(
                &format!("api.github.com/repos/acme/{name}/collaborators/ada/permission"),
                json!({ "role_name": "admin" }),
            )
            .with(
                &format!("api.github.com/repositories/{repo_id}"),
                json!({ "id": repo_id, "full_name": format!("acme/{name}"), "private": true, "license": null }),
            )
            .with(
                &format!("api.github.com/repos/acme/{name}"),
                json!({ "id": repo_id, "private": true, "license": null }),
            );
    }
    fake
}

/// Acme's 300 repositories as Ada's sign-in lists them through installation 7: `acme/repo-001`… plus web and app.
fn three_hundred() -> Vec<Reachable> {
    let mut names: Vec<(String, String)> =
        (1..=298).map(|n| (format!("acme/repo-{n:03}"), (1000 + n).to_string())).collect();
    names.push(("acme/web".into(), "42".into()));
    names.push(("acme/app".into(), "44".into()));
    names
        .into_iter()
        .map(|(name, id)| Reachable {
            installation_id: "7".into(),
            repository: Repository::parse(&name).expect("a repository").with_id(Some(id)),
            permission: Permission::Admin,
            private: true,
            archived: false,
        })
        .collect()
}

/// Nathan's case, at scale: an organization with 300 repositories, installed on all of them. Setting it up takes a few
/// GitHub calls and makes no projects; the picker pages and searches them with none; picking two makes exactly two.
#[laravel::test(app = github)]
async fn three_hundred_repositories_set_up_in_a_few_calls_and_two_picked_make_two(
    app: Application,
) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")], &three_hundred()).await?;
    let github = acme_all("7");

    let started = std::time::Instant::now();
    let done = installations::set_up(&github_app(), &ada, "7").await?;
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "{:?}", started.elapsed());
    assert_eq!(done.organization, "acme");
    let org = Organization::query().filter(Organization::slug.eq("acme")).first().await?.expect("acme");
    assert!(projects(org.id).await?.is_empty(), "no projects made by setting it up");
    let calls = github.sent().len();
    assert!(calls <= 5, "setting up made {calls} GitHub calls");

    // Paged and searched from the database: no GitHub call
    let path = "/api/ui/orgs/acme/repositories";
    let first = ui(&app, &ada, "GET", path, None).await;
    first.assert_ok().assert_json_path("total", 300).assert_json_path("per_page", 50);
    assert_eq!(first.json()["repositories"].as_array().map(Vec::len), Some(50));
    let last = ui(&app, &ada, "GET", &format!("{path}?page=6"), None).await.json().clone();
    assert_eq!(last["repositories"].as_array().map(Vec::len), Some(50));
    let beyond = ui(&app, &ada, "GET", &format!("{path}?page=7"), None).await.json().clone();
    assert_eq!(beyond["repositories"].as_array().map(Vec::len), Some(0));
    let found = ui(&app, &ada, "GET", &format!("{path}?q=REPO-29"), None).await.json().clone();
    assert_eq!(found["total"], 9, "repo-290 to repo-298: {found}");
    assert_eq!(github.sent().len(), calls, "the picker made GitHub calls");

    let too_many: Vec<String> = (1..=501).map(|n| (1000 + n).to_string()).collect();
    ui(&app, &ada, "POST", path, Some(json!({ "repository_ids": too_many }))).await.assert_status(422);
    let pick = ui(&app, &ada, "POST", path, Some(json!({ "repository_ids": ["42", "44"] }))).await;
    pick.assert_ok().assert_json_path("total", 2);
    let id = pick.json()["id"].as_i64().unwrap();
    let progress = ui(&app, &ada, "GET", &format!("/api/ui/orgs/acme/repository-imports/{id}"), None).await;
    progress.assert_ok().assert_json_path("finished", true).assert_json_path("error", serde_json::Value::Null);
    assert_eq!(progress.json()["linked"].as_array().map(Vec::len), Some(2), "{}", progress.json());
    let made: Vec<String> = projects(org.id).await?.into_iter().map(|(slug, _, _)| slug).collect();
    assert_eq!(made, vec!["app".to_string(), "web".to_string()], "exactly the two picked");
    let status = app.get("/status").await.json().clone();
    assert_eq!(status["stalled_repository_import_seconds"], 0, "{status}");
    Ok(())
}

/// Uninstalled and installed again (a new installation ID): the projects move to the new one, setting it up finds the
/// same organization, and nothing new is made.
#[laravel::test(app = github)]
async fn a_reinstall_moves_projects_to_the_new_installation_with_no_new_organization(
    app: Application,
) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")], &three_hundred()).await?;
    let _github = acme_all("7");
    installations::set_up(&github_app(), &ada, "7").await?;
    let path = "/api/ui/orgs/acme/repositories";
    ui(&app, &ada, "POST", path, Some(json!({ "repository_ids": ["42"] }))).await.assert_ok();
    let org = Organization::query().filter(Organization::slug.eq("acme")).first().await?.expect("acme");
    let orgs_before: Option<i64> = db::query!("SELECT COUNT(*) FROM organizations").scalar().await?;

    let account = json!({ "id": 5005, "login": "acme", "type": "Organization" });
    let web = json!([{ "full_name": "acme/web", "id": 42 }]);
    let _github = acme_all("8").with("api.github.com/repositories/42/collaborators*", json!([]));
    deliver(
        &app,
        "installation",
        json!({ "action": "deleted", "installation": { "id": 7, "account": account },
        "sender": { "id": 1001 }, "repositories": web }),
    )
    .await
    .assert_ok();
    deliver(
        &app,
        "installation",
        json!({ "action": "created", "installation": { "id": 8, "account": account },
        "sender": { "id": 1001 }, "repositories": web }),
    )
    .await
    .assert_ok()
    .assert_json_path("linked", 1);
    assert_eq!(
        projects(org.id).await?,
        vec![("web".into(), Some("https://github.com/acme/web".into()), Some("8".into()))]
    );

    let done = installations::set_up(&github_app(), &ada, "8").await?;
    assert_eq!(done.organization, "acme", "found again by the account");
    assert!(!done.organization_created);
    let orgs_after: Option<i64> = db::query!("SELECT COUNT(*) FROM organizations").scalar().await?;
    assert_eq!(orgs_after, orgs_before, "no new organization");
    assert_eq!(projects(org.id).await?.len(), 1, "no new projects");
    let old: Option<bool> =
        db::query!("SELECT deleted_at IS NOT NULL FROM github_installations WHERE installation_id = '7'")
            .scalar()
            .await?;
    assert_eq!(old, Some(true));
    Ok(())
}

/// The App is public: a stranger's installation (no VisualCI user) is recorded and left unclaimed, and its deliveries
/// answer 200 without queueing anything that retries.
#[laravel::test(app = github)]
async fn a_strangers_installation_stays_unclaimed_without_errors(app: Application) -> laravel::Result<()> {
    let account = json!({ "id": 7777, "login": "stranger", "type": "User" });
    let repo = json!({ "id": 9001, "full_name": "stranger/site" });
    let _github = client::fake().with("api.github.com/app/installations/77", json!({ "id": 77 }));
    deliver(
        &app,
        "installation",
        json!({ "action": "created", "installation": { "id": 77, "account": account },
        "sender": { "id": 7777 }, "repositories": [repo] }),
    )
    .await
    .assert_ok()
    .assert_json_path("installations.installation", "recorded");
    for (kind, event) in [
        (
            "push",
            json!({ "ref": "refs/heads/main", "deleted": true, "repository": repo, "installation": { "id": 77 } }),
        ),
        (
            "workflow_run",
            json!({ "action": "completed", "repository": repo, "installation": { "id": 77 },
            "workflow_run": { "head_sha": "abc", "conclusion": "failure", "html_url": "https://github.com/stranger/site/actions/runs/1" } }),
        ),
        (
            "installation_repositories",
            json!({ "action": "added", "installation": { "id": 77, "account": account },
            "sender": { "id": 7777 }, "repositories_added": [repo] }),
        ),
    ] {
        deliver(&app, kind, event).await.assert_ok();
    }
    let row = db::query!("SELECT organization_id, installed_by FROM github_installations WHERE installation_id = '77'")
        .select_one()
        .await?
        .expect("recorded");
    assert_eq!(row.try_get::<Option<i64>>("organization_id")?, None, "unclaimed");
    assert_eq!(row.try_get::<Option<String>>("installed_by")?.as_deref(), Some("7777"));
    let queued: Option<i64> = db::query!("SELECT COUNT(*) FROM failed_jobs").scalar().await?;
    assert_eq!(queued, Some(0));
    let projects: Option<i64> = db::query!("SELECT COUNT(*) FROM projects").scalar().await?;
    assert_eq!(projects, Some(0));
    Ok(())
}

/// One person, two installations (her own account and Acme): each maps to its organization, and each picker lists
/// only its installation's repositories.
#[laravel::test(app = github)]
async fn two_installations_each_get_their_own_picker(app: Application) -> laravel::Result<()> {
    let (ada, own) = ada().await?;
    let mut listed = three_hundred();
    listed.push(Reachable {
        installation_id: "9".into(),
        repository: Repository::parse("ada/notes").expect("a repository").with_id(Some("77".into())),
        permission: Permission::Admin,
        private: false,
        archived: false,
    });
    remember(
        ada.id,
        &[installation("7", "5005", "acme", "Organization"), installation("9", "1001", "ada", "User")],
        &listed,
    )
    .await?;
    let _github = acme_all("7")
        .with("api.github.com/app/installations/9", json!({ "id": 9, "repository_selection": "selected" }))
        .with("api.github.com/app/installations/9/access_tokens", json!({ "token": "t" }));
    assert_eq!(installations::set_up(&github_app(), &ada, "9").await?.organization, own.slug, "hers: her organization");
    assert_eq!(installations::set_up(&github_app(), &ada, "7").await?.organization, "acme");

    let mine = ui(&app, &ada, "GET", &format!("/api/ui/orgs/{}/repositories", own.slug), None).await.json().clone();
    assert_eq!(mine["total"], 1, "{mine}");
    assert_eq!(mine["repositories"][0]["full_name"], "ada/notes");
    let acme = ui(&app, &ada, "GET", "/api/ui/orgs/acme/repositories?installation=7", None).await.json().clone();
    assert_eq!(acme["total"], 300);
    let none = ui(&app, &ada, "GET", "/api/ui/orgs/acme/repositories?installation=9", None).await.json().clone();
    assert_eq!(none["total"], 0, "her own installation's repositories aren't Acme's");
    Ok(())
}

/// GitHub for linking any of Acme's 300 repositories (`three_hundred`): the App installed (7), Ada an admin of each.
fn acme_three_hundred() -> client::HttpFake {
    let by_id: std::collections::HashMap<String, String> = three_hundred()
        .into_iter()
        .map(|r| (r.repository.id.clone().expect("an ID"), r.repository.path.clone()))
        .collect();
    let by_name: std::collections::HashMap<String, String> =
        by_id.iter().map(|(k, v)| (v.clone(), k.clone())).collect();
    client::fake().with("api.github.com/*", move |r: &client::Request| -> client::FakeResponse {
        let path = r.url().split_once("api.github.com").map_or("", |(_, p)| p).split('?').next().unwrap_or("");
        if path.ends_with("/access_tokens") {
            return client::response().json(json!({ "token": "t" }));
        }
        if path == "/user/1001" {
            return client::response().json(json!({ "id": 1001, "login": "ada" }));
        }
        if path.ends_with("/collaborators/ada/permission") {
            return client::response().json(json!({ "role_name": "admin" }));
        }
        if path.ends_with("/collaborators/ada") {
            return client::response().status(204);
        }
        if path.ends_with("/installation") {
            return client::response().json(json!({ "id": 7 }));
        }
        if let Some(id) = path.strip_prefix("/repositories/") {
            return match by_id.get(id) {
                Some(name) => client::response().json(json!({
                    "id": id.parse::<i64>().unwrap(), "full_name": name, "private": true, "license": null,
                })),
                None => client::response().status(404).json(json!({})),
            };
        }
        if let Some(name) = path.strip_prefix("/repos/") {
            return match by_name.get(name) {
                Some(id) => client::response()
                    .json(json!({ "id": id.parse::<i64>().unwrap(), "private": true, "license": null })),
                None => client::response().status(404).json(json!({})),
            };
        }
        client::response().status(404).json(json!({}))
    })
}

/// A large organization picks all 300 repositories at once: accepted, and the queued job makes them projects
/// `IMPORT_BATCH` at a time, each run queueing the next.
#[laravel::test(app = github)]
async fn three_hundred_picked_at_once_are_made_in_batches(app: Application) -> laravel::Result<()> {
    use installations::{IMPORT_BATCH, ImportRepositories, import_batch};
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")], &three_hundred()).await?;
    {
        let _github = acme_all("7");
        installations::set_up(&github_app(), &ada, "7").await?;
    }
    let jobs = laravel::queue::fake();
    let ids: Vec<String> = three_hundred().iter().map(|r| r.repository.id.clone().expect("an ID")).collect();
    let pick = ui(&app, &ada, "POST", "/api/ui/orgs/acme/repositories", Some(json!({ "repository_ids": ids }))).await;
    pick.assert_ok().assert_json_path("total", 300);
    jobs.assert_pushed_times::<ImportRepositories>(1);
    let id = pick.json()["id"].as_i64().unwrap();

    let _github = acme_three_hundred();
    let mut runs = 0;
    loop {
        runs += 1;
        let more = import_batch(id).await?;
        let state = installations::import_state(
            Organization::query().filter(Organization::slug.eq("acme")).first().await?.expect("acme").id,
            id,
        )
        .await?;
        let done = state["linked"].as_array().map_or(0, Vec::len) + state["skipped"].as_array().map_or(0, Vec::len);
        assert_eq!(done, (runs * IMPORT_BATCH).min(300), "run {runs}: {state}");
        if !more {
            assert_eq!(state["finished"], true);
            assert_eq!(state["linked"].as_array().map(Vec::len), Some(300), "{}", state["skipped"]);
            break;
        }
        assert!(runs < 100, "it ends");
    }
    assert_eq!(runs, 300 / IMPORT_BATCH);
    Ok(())
}

/// The pick limits say when to try again: 500 repositories an hour for one person, 2,000 a day for an organization.
#[laravel::test(app = github)]
async fn past_the_pick_limits_the_refusal_says_when_to_try_again(app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")], &three_hundred()).await?;
    {
        let _github = acme_all("7");
        installations::set_up(&github_app(), &ada, "7").await?;
    }
    let org = Organization::query().filter(Organization::slug.eq("acme")).first().await?.expect("acme");
    let (org_id, ada_id) = (org.id, ada.id);
    // Earlier picks: 450 of Ada's in the last hour (the oldest 40 minutes ago), and 1,700 of the organization's today
    let many = |n: usize| serde_json::Value::Array(vec![json!({ "repository_id": "0" }); n]).to_string();
    for (n, ago, user) in
        [(200, "40 minutes", Some(ada_id)), (250, "10 minutes", Some(ada_id)), (1250, "5 hours", None)]
    {
        let requested = many(n);
        db::query!(
            "INSERT INTO repository_imports (organization_id, user_id, requested, finished_at, created_at) \
             VALUES ({org_id}, {user}, {requested}::jsonb, now(), now() - {ago}::interval)"
        )
        .insert()
        .await?;
    }
    let _jobs = laravel::queue::fake();
    let ids: Vec<String> = three_hundred().iter().take(60).map(|r| r.repository.id.clone().expect("an ID")).collect();
    let r = ui(&app, &ada, "POST", "/api/ui/orgs/acme/repositories", Some(json!({ "repository_ids": ids }))).await;
    r.assert_status(429);
    let text = r.text();
    let free: Option<String> =
        db::query!("SELECT to_char((now() - interval '40 minutes' + interval '1 hour') AT TIME ZONE 'UTC', 'HH24:MI')")
            .scalar()
            .await?;
    assert!(text.contains("You've added 450 repositories in the last hour"), "{text}");
    assert!(text.contains(&format!("try again at {} UTC", free.unwrap())), "{text}");

    // Within Ada's hour, but past the organization's day
    let few: Vec<String> = three_hundred().iter().take(40).map(|r| r.repository.id.clone().expect("an ID")).collect();
    db::query!("UPDATE repository_imports SET user_id = NULL WHERE created_at < now() - interval '30 minutes'")
        .update()
        .await?;
    let older = many(300);
    db::query!(
        "INSERT INTO repository_imports (organization_id, user_id, requested, created_at) \
         VALUES ({org_id}, NULL, {older}::jsonb, now() - interval '2 hours')"
    )
    .insert()
    .await?;
    let r = ui(&app, &ada, "POST", "/api/ui/orgs/acme/repositories", Some(json!({ "repository_ids": few }))).await;
    r.assert_status(429);
    let text = r.text();
    assert!(text.contains("This organization has added 2000 repositories in the last day"), "{text}");
    // When the oldest of today's picks leaves the day: tomorrow, unless it's just after midnight, so with its date
    let expected: Option<String> = db::query!(
        "SELECT to_char(t, 'HH24:MI') || ' UTC' || CASE WHEN t::date <> (now() AT TIME ZONE 'UTC')::date \
           THEN to_char(t, ' \"on\" FMDD Mon') ELSE '' END \
         FROM (SELECT (now() - interval '5 hours' + interval '1 day') AT TIME ZONE 'UTC' AS t) x"
    )
    .scalar()
    .await?;
    let expected = expected.unwrap();
    assert!(text.contains(&format!("try again at {expected}.")), "{text} / {expected}");
    Ok(())
}

/// For an installation the sign-in listed only part of (a large organization), the picker's search asks GitHub once
/// and finds a repository past the cap; for one listed completely, search stays in the database. Searches of GitHub
/// are limited per person.
#[laravel::test(app = github)]
async fn a_search_finds_a_repository_past_the_cap_on_github(app: Application) -> laravel::Result<()> {
    use app::forge::Listing;
    use installations::{SEARCHES_PER_MINUTE, remember_listings};
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")], &three_hundred()).await?;
    {
        let _github = acme_all("7");
        installations::set_up(&github_app(), &ada, "7").await?;
    }
    let listing = |total: i32| Listing { installation_id: "7".into(), listed: 300, total: Some(total) };
    let token = laravel::auth::social::Token {
        access: "user-token".into(),
        refresh: None,
        expires_at: None,
        scopes: Vec::new(),
    };
    app::forge::github::remember_user_token(ada.id, &token).await;
    let github = client::fake().with(
        "api.github.com/search/repositories*",
        json!({ "total_count": 1, "items": [{ "id": 777_001, "full_name": "acme/far-away", "private": true,
                 "archived": false, "owner": { "login": "acme" },
                 "permissions": { "admin": true, "maintain": true, "push": true, "triage": true, "pull": true } }] }),
    );
    let path = "/api/ui/orgs/acme/repositories";

    // Listed completely: searching stays in the database
    remember_listings(ada.id, &[listing(300)]).await?;
    let r = ui(&app, &ada, "GET", &format!("{path}?q=far-away"), None).await;
    r.assert_ok().assert_json_path("total", 0).assert_json_path("search", "local");
    assert_eq!(github.sent().len(), 0);

    // 300 of 1,500 listed: the search asks GitHub once, as Ada, and finds it
    // The search limit refills one search every two seconds, so the clock stops before the first: a slow machine
    // taking more than that over the searches below let the last one through.
    app.freeze_time();
    remember_listings(ada.id, &[listing(1500)]).await?;
    let r = ui(&app, &ada, "GET", &format!("{path}?q=far-away"), None).await;
    r.assert_ok().assert_json_path("search", "github").assert_json_path("total", 1);
    assert_eq!(r.json()["repositories"][0]["full_name"], "acme/far-away");
    assert_eq!(r.json()["repositories"][0]["can_add"], true);
    assert_eq!(r.json()["installations"][0]["listed"], 300);
    assert_eq!(r.json()["installations"][0]["total"], 1500);
    assert_eq!(github.sent().len(), 1);
    let sent = &github.sent()[0];
    assert!(sent.has_header("authorization", "Bearer user-token"), "as Ada");
    let q = sent.url().to_string();
    assert!(q.contains("org%3Aacme") || q.contains("org:acme"), "{q}");
    // Browsing without a search makes no call
    ui(&app, &ada, "GET", path, None).await.assert_ok().assert_json_path("search", "local");
    assert_eq!(github.sent().len(), 1);

    // At most SEARCHES_PER_MINUTE GitHub searches a minute for one person
    for _ in 1..SEARCHES_PER_MINUTE {
        ui(&app, &ada, "GET", &format!("{path}?q=far"), None).await.assert_ok().assert_json_path("search", "github");
    }
    let r = ui(&app, &ada, "GET", &format!("{path}?q=far"), None).await;
    r.assert_ok().assert_json_path("search", "rate_limited").assert_json_path("total", 1);
    assert_eq!(github.sent().len(), SEARCHES_PER_MINUTE as usize);
    Ok(())
}

/// Two picks at once can't each fit under a limit their sum passes: the limit is checked and the pick recorded under the
/// person's and the organization's locks.
#[laravel::test(app = github)]
async fn picks_made_at_once_share_the_limit(app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    remember(ada.id, &[installation("7", "5005", "acme", "Organization")], &three_hundred()).await?;
    {
        let _github = acme_all("7");
        installations::set_up(&github_app(), &ada, "7").await?;
    }
    let _jobs = laravel::queue::fake();
    let ids: Vec<String> = three_hundred().iter().map(|r| r.repository.id.clone().expect("an ID")).collect();
    let path = "/api/ui/orgs/acme/repositories";
    let (a, b) = tokio::join!(
        ui(&app, &ada, "POST", path, Some(json!({ "repository_ids": ids[..280].to_vec() }))),
        ui(&app, &ada, "POST", path, Some(json!({ "repository_ids": ids[..260].to_vec() }))),
    );
    let statuses = [a.status().as_u16(), b.status().as_u16()];
    assert_eq!(statuses.iter().filter(|s| **s == 200).count(), 1, "{statuses:?}: 280 + 260 is past 500 an hour");
    assert_eq!(statuses.iter().filter(|s| **s == 429).count(), 1, "{statuses:?}");
    let recorded: Option<i64> =
        db::query!("SELECT COALESCE(SUM(jsonb_array_length(requested)), 0)::BIGINT FROM repository_imports")
            .scalar()
            .await?;
    assert!(recorded.unwrap_or(0) <= app::forge::pick_limits::PICKS_PER_PERSON_PER_HOUR, "{recorded:?}");
    Ok(())
}

/// Signing out forgets the GitHub token kept from the sign-in for the picker's search.
#[laravel::test(app = github)]
async fn signing_out_forgets_the_kept_github_token(app: Application) -> laravel::Result<()> {
    let (ada, _) = ada().await?;
    let token = laravel::auth::social::Token {
        access: "user-token".into(),
        refresh: None,
        expires_at: None,
        scopes: Vec::new(),
    };
    app::forge::github::remember_user_token(ada.id, &token).await;
    assert_eq!(app::forge::github::user_token(ada.id).await.as_deref(), Some("user-token"));
    app.post("/auth/logout")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .header("accept", "application/json")
        .await
        .assert_ok();
    assert_eq!(app::forge::github::user_token(ada.id).await, None);
    Ok(())
}

/// A deleted project's repository can be picked again, and adding it makes a fresh project with the freed slug.
#[laravel::test(app = github)]
async fn a_deleted_projects_repository_is_pickable_again_and_makes_a_fresh_project(
    app: Application,
) -> laravel::Result<()> {
    let (ada, org) = ada().await?;
    let listed = reach(&[("ada/web", "42", Permission::Maintain)]);
    remember(ada.id, &[installation("7", "1001", "ada", "User")], &listed).await?;
    let _github = granted("ada");
    installations::set_up(&github_app(), &ada, "7").await?;
    let path = format!("/api/ui/orgs/{}/repositories", org.slug);
    ui(&app, &ada, "POST", &path, Some(json!({ "repository_ids": ["42"] }))).await.assert_ok();
    let first: i64 =
        db::query!("SELECT id FROM projects WHERE slug = 'web' AND deleted_at IS NULL").scalar().await?.unwrap();

    app.delete(format!("/api/ui/orgs/{}/projects/web", org.slug))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .header("accept", "application/json")
        .json(json!({ "confirm": "web" }))
        .await
        .assert_ok();
    let page = ui(&app, &ada, "GET", &path, None).await.json().clone();
    assert_eq!(page["repositories"][0]["project"], serde_json::Value::Null, "{page}");
    assert_eq!(page["repositories"][0]["can_add"], true, "{page}");

    let pick = ui(&app, &ada, "POST", &path, Some(json!({ "repository_ids": ["42"] }))).await;
    pick.assert_ok();
    let id = pick.json()["id"].as_i64().expect("the pick's id");
    let progress = ui(&app, &ada, "GET", &format!("/api/ui/orgs/{}/repository-imports/{id}", org.slug), None).await;
    progress.assert_ok().assert_json_path("linked.0.project", "web");
    let fresh: i64 =
        db::query!("SELECT id FROM projects WHERE slug = 'web' AND deleted_at IS NULL").scalar().await?.unwrap();
    assert_ne!(fresh, first, "a fresh project, with the deleted one's slug");
    Ok(())
}
