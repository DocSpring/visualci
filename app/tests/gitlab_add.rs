//! Adding a GitLab project from the web app (sc-11968): one URL makes a project and links it, or waits for
//! VisualCI's bot to be invited; refusals say why in a few words, and a refused link leaves no project behind. These
//! tests' server has no GitHub App configured (no app ID or key): adding a GitLab project needs only GitLab's settings.

use app::forge::gitlab_add::{GITLAB_DOWN, NOT_GITLAB, NOT_MAINTAINER, OTHER_GITLAB, SIGNED_OUT};
use app::models::{Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

fn gitlab() -> Application {
    app::testing::configure().with_env("VISUALCI_GITLAB_BOT_TOKEN", "bot-token").create()
}

const PROJECT: &str = "gitlab.com/api/v4/projects/acme%2Fweb";
const ADA_THERE: &str = "gitlab.com/api/v4/projects/acme%2Fweb/members/all/2002";

/// Ada, admin of `acme` and signed in with GitLab when `signed_in`, and Bob, a member.
async fn people(signed_in: bool) -> laravel::Result<(User, User)> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let bob = create!(User { pid: laravel::str::uuid7(), name: "Bob", email: "bob@example.com", staff: false }).await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    fixtures::member(&org, &bob, "member").await?;
    if signed_in {
        let id = ada.id;
        db::query!(
            "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
             VALUES ({id}, 'gitlab', '', '2002', 'ada', now(), now())"
        )
        .insert()
        .await?;
    }
    Ok((ada, bob))
}

/// GitLab as the bot sees acme/web: unreachable (`None`), or reached as a Developer with Ada at `ada_level`.
fn gitlab_says(ada_level: Option<i64>) -> client::HttpFake {
    match ada_level {
        None => client::fake()
            .with(PROJECT, client::response().status(404).json(json!({ "message": "404 Project Not Found" }))),
        Some(level) => client::fake()
            .with(PROJECT, json!({ "id": 9, "permissions": { "project_access": { "access_level": 30 } } }))
            .with(ADA_THERE, json!({ "access_level": level })),
    }
}

async fn projects() -> laravel::Result<Vec<String>> {
    let rows = db::query!("SELECT slug FROM projects WHERE deleted_at IS NULL ORDER BY id").select().await?;
    rows.iter().map(|r| r.try_get("slug")).collect()
}

#[laravel::test(app = gitlab)]
async fn a_project_waits_for_the_bot_then_links_once_it_and_its_maintainer_are_found(
    app: Application,
) -> laravel::Result<()> {
    let (ada, bob) = people(true).await?;
    let add = "/api/ui/orgs/acme/gitlab-projects";
    let url = json!({ "url": "https://gitlab.com/acme/web" });
    app.post(add).acting_as(&bob).json(url.clone()).await.assert_status(403);

    let unreachable = gitlab_says(None);
    let waiting = app.post(add).acting_as(&ada).json(url.clone()).await;
    waiting.assert_ok().assert_json_path("state", "waiting").assert_json_path("project", "web");
    waiting.assert_json_path("url", "https://gitlab.com/acme/web");
    let web = Project::query().filter(Project::slug.eq("web")).first().await?.expect("web");
    assert_eq!((web.forge.as_deref(), web.repository_url.as_deref()), (None, None), "nothing linked before the bot");
    let settings = app.get("/api/ui/orgs/acme/projects/web").acting_as(&ada).await.assert_ok().json().clone();
    assert_eq!(settings["project"]["gitlab_pending_url"], "https://gitlab.com/acme/web", "{settings}");
    assert!(settings["gitlab_webhook"].is_null(), "no webhook to set up while the bot can't reach it: {settings}");
    assert!(settings["project"].get("link_lost_fix").is_none(), "the waiting panel's invite button is the fix");
    // Adding it again comes back to the same project; checking before the invitation still waits
    app.post(add)
        .acting_as(&ada)
        .json(json!({ "url": "https://gitlab.com/acme/web/" }))
        .await
        .assert_json_path("project", "web");
    let check = "/api/ui/orgs/acme/projects/web/gitlab-check";
    app.post(check).acting_as(&ada).json(json!({})).await.assert_ok().assert_json_path("state", "waiting");
    app.post(check).acting_as(&bob).json(json!({})).await.assert_status(403);
    drop(unreachable);

    // The bot is in, but Ada is a Developer: refused, and still waiting
    let developer = gitlab_says(Some(30));
    app.post(check)
        .acting_as(&ada)
        .json(json!({}))
        .await
        .assert_status(400)
        .assert_json_path("description", NOT_MAINTAINER);
    assert!(app::forge::gitlab_add::pending_url(web.id).await?.is_some());
    drop(developer);

    let _maintainer = gitlab_says(Some(40));
    app.post(check).acting_as(&ada).json(json!({})).await.assert_ok().assert_json_path("state", "linked");
    let web = Project::find_or_fail(web.id).await?;
    assert_eq!(web.forge.as_deref(), Some("gitlab"));
    assert_eq!(web.forge_installation.as_deref(), Some("bot"));
    assert_eq!(app::forge::gitlab_add::pending_url(web.id).await?, None);
    assert_eq!(projects().await?, ["web"]);
    Ok(())
}

#[laravel::test(app = gitlab)]
async fn a_reachable_project_links_at_once_and_a_refusal_leaves_no_project(app: Application) -> laravel::Result<()> {
    let (ada, _) = people(true).await?;
    let add = "/api/ui/orgs/acme/gitlab-projects";
    let developer = gitlab_says(Some(30));
    let refused = app.post(add).acting_as(&ada).json(json!({ "url": "https://gitlab.com/acme/web" })).await;
    refused.assert_status(400).assert_json_path("description", NOT_MAINTAINER);
    assert!(projects().await?.is_empty(), "a refusal makes no project");
    drop(developer);

    let _maintainer = gitlab_says(Some(40));
    let linked = app.post(add).acting_as(&ada).json(json!({ "url": "https://gitlab.com/acme/web" })).await;
    linked.assert_ok().assert_json_path("state", "linked").assert_json_path("project", "web");
    // Linked already: link_repository's refusal comes back, and the project made for it goes
    let again = app.post(add).acting_as(&ada).json(json!({ "url": "https://gitlab.com/acme/web" })).await;
    again.assert_status(400);
    assert!(again.text().contains("already linked to the project acme/web"), "{}", again.text());
    assert_eq!(projects().await?, ["web"]);
    Ok(())
}

#[laravel::test(app = gitlab)]
async fn a_url_it_cant_add_says_why_in_a_few_words(app: Application) -> laravel::Result<()> {
    let (ada, _) = people(false).await?;
    let add = "/api/ui/orgs/acme/gitlab-projects";
    for (url, why) in [
        ("https://github.com/acme/web", NOT_GITLAB),
        ("acme web", NOT_GITLAB),
        ("https://gitlab.com/acme", NOT_GITLAB),
        ("https://gitlab.acme.test/acme/web", OTHER_GITLAB),
        ("https://ada@gitlab.com/acme/web", NOT_GITLAB),
        ("https://evil.example/x@gitlab.com/acme/web", NOT_GITLAB),
        ("https://gitlab.com/acme/web", SIGNED_OUT),
        // A page of the project, copied from the address bar, names the project (ci's review of #693, F01)
        ("https://gitlab.com/acme/web/-/tree/main", SIGNED_OUT),
        ("https://gitlab.com/acme/web/-/merge_requests/7", SIGNED_OUT),
        ("https://gitlab.com/acme/web?tab=readme", SIGNED_OUT),
        ("https://gitlab.com/acme/web#install", SIGNED_OUT),
        ("http://gitlab.com/acme/web", SIGNED_OUT),
    ] {
        let refused = app.post(add).acting_as(&ada).json(json!({ "url": url })).await;
        refused.assert_status(400);
        assert_eq!(refused.json()["description"], why, "{url}");
    }
    assert!(projects().await?.is_empty());
    Ok(())
}

/// ci's review of #693: "Check again" from an admin not signed in with GitLab says to sign in (F02), a copied page's
/// URL waits as the project itself, and GitLab failing is a short answer, not a 500.
#[laravel::test(app = gitlab)]
async fn a_copied_page_waits_as_its_project_and_check_needs_a_gitlab_sign_in(app: Application) -> laravel::Result<()> {
    let (ada, _) = people(true).await?;
    let add = "/api/ui/orgs/acme/gitlab-projects";
    let down = client::fake().with(PROJECT, client::response().status(500).json(json!({})));
    let failed = app.post(add).acting_as(&ada).json(json!({ "url": "https://gitlab.com/acme/web" })).await;
    failed.assert_status(400).assert_json_path("description", GITLAB_DOWN);
    assert!(projects().await?.is_empty());
    drop(down);

    let _unreachable = gitlab_says(None);
    let waiting =
        app.post(add).acting_as(&ada).json(json!({ "url": "https://gitlab.com/acme/web/-/tree/main?x=1" })).await;
    waiting.assert_ok().assert_json_path("state", "waiting").assert_json_path("url", "https://gitlab.com/acme/web");
    let id = ada.id;
    db::query!("DELETE FROM identities WHERE user_id = {id}").delete().await?;
    let check = app.post("/api/ui/orgs/acme/projects/web/gitlab-check").acting_as(&ada).json(json!({})).await;
    check.assert_status(400).assert_json_path("description", SIGNED_OUT);
    Ok(())
}

/// A server whose bot is on its own GitLab (`VISUALCI_GITLAB_URL`), not gitlab.com. The host is this test's alone:
/// the GitLabs whose URLs parse are the process's, shared by every test.
fn self_managed() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_GITLAB_BOT_TOKEN", "bot-token")
        .with_env("VISUALCI_GITLAB_URL", "http://gitlab.self-managed.test:8929")
        .create()
}

#[laravel::test(app = self_managed)]
async fn a_project_on_the_bots_own_gitlab_links(app: Application) -> laravel::Result<()> {
    let (ada, _) = people(false).await?;
    let id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'gitlab', 'http://gitlab.self-managed.test:8929', '2002', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let _gitlab = client::fake()
        .with(
            "gitlab.self-managed.test:8929/api/v4/projects/acme%2Fweb",
            json!({ "id": 9, "permissions": { "project_access": { "access_level": 30 } } }),
        )
        .with(
            "gitlab.self-managed.test:8929/api/v4/projects/acme%2Fweb/members/all/2002",
            json!({ "access_level": 40 }),
        );
    let url = json!({ "url": "http://gitlab.self-managed.test:8929/acme/web" });
    let linked = app.post("/api/ui/orgs/acme/gitlab-projects").acting_as(&ada).json(url).await;
    linked
        .assert_ok()
        .assert_json_path("state", "linked")
        .assert_json_path("url", "http://gitlab.self-managed.test:8929/acme/web");
    Ok(())
}

/// The bot removed: the sync's unlink says so on the project with the fix, and waits for the bot again, so "Check
/// again" links it once the bot is back, and the line goes (sc-11971).
#[laravel::test(app = gitlab)]
async fn a_link_the_bot_lost_says_so_until_check_again_links_it(app: Application) -> laravel::Result<()> {
    let (ada, _) = people(true).await?;
    let add = "/api/ui/orgs/acme/gitlab-projects";
    let maintainer = gitlab_says(Some(40));
    app.post(add).acting_as(&ada).json(json!({ "url": "https://gitlab.com/acme/web" })).await.assert_ok();
    drop(maintainer);
    let web = Project::query().filter(Project::slug.eq("web")).first().await?.expect("web");
    app::forge::link_lost::unlink_lost(web.id, app::forge::link_lost::Lost::Reach).await?;

    let settings = app.get("/api/ui/orgs/acme/projects/web").acting_as(&ada).await.assert_ok().json().clone();
    let lost = "VisualCI's bot can't reach acme/web any more. Invite @visualci to it as a Developer.";
    assert_eq!(settings["project"]["link_lost"], lost, "{settings}");
    assert_eq!(settings["project"]["gitlab_pending_url"], "https://gitlab.com/acme/web", "{settings}");

    let _back = gitlab_says(Some(40));
    let check = "/api/ui/orgs/acme/projects/web/gitlab-check";
    app.post(check).acting_as(&ada).json(json!({})).await.assert_ok().assert_json_path("state", "linked");
    let settings = app.get("/api/ui/orgs/acme/projects/web").acting_as(&ada).await.assert_ok().json().clone();
    assert!(settings["project"].get("link_lost").is_none(), "{settings}");
    assert_eq!(settings["project"]["forge_app_installed"], true, "{settings}");
    assert!(settings["gitlab_webhook"].is_object(), "linked again, its webhook can be set up: {settings}");
    Ok(())
}
