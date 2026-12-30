//! Onboarding events (`app::onboarding`): each step an outside organization takes is posted to the team's webhook
//! once, with no one's name or email in it; staff organizations send nothing; someone stuck is posted once, one post
//! per organization however many projects it linked.

use app::onboarding::PostOnboardingEvents;
use app::testing::fixtures::{member, organization, project};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

const HOOK: &str = "https://hooks.visualci.test/onboarding/secret";

fn with_webhook() -> Application {
    app::testing::configure().with_env("VISUALCI_ONBOARDING_WEBHOOK_URL", HOOK).create()
}

async fn person(name: &str, email: &str, staff: bool) -> laravel::Result<app::models::User> {
    create!(app::models::User { pid: laravel::str::uuid7(), name: name, email: email, staff: staff }).await
}

async fn keys() -> laravel::Result<Vec<String>> {
    let rows = db::query!("SELECT key FROM onboarding_events ORDER BY key").select().await?;
    rows.iter().map(|r| r.try_get::<String>("key")).collect()
}

#[laravel::test(app = with_webhook)]
async fn each_step_of_an_outside_organization_is_posted_once(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with("hooks.visualci.test/*", json!({}));
    let ada = person("Ada Lovelace", "ada@example.com", false).await?;
    let acme = organization("acme").await?;
    member(&acme, &ada, "admin").await?;
    let pdfs = project(&acme, "pdfs").await?;
    let pid = pdfs.id;
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({pid}, 'ci', 'hash-1', 'vci_', now(), now())"
    )
    .insert()
    .await?;
    let build: i64 = db::query!(
        "INSERT INTO builds (pid, project_id, number, commit_sha, branch, state, error_code, error) \
         VALUES (gen_random_uuid(), {pid}, 1, 'abc', 'main', 'failed', 'no_snapshots', 'the build had no snapshots') \
         RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    db::query!("INSERT INTO reviews (build_id, action, source) VALUES ({build}, 'approve', 'mcp')").insert().await?;

    // VisualCI's own: a staff member's organization and project send nothing
    let sam = person("Sam", "sam@visualci.com", true).await?;
    let ours = organization("ours").await?;
    member(&ours, &sam, "admin").await?;
    project(&ours, "internal").await?;

    PostOnboardingEvents.dispatch().await?;
    let ada_id = ada.id;
    let expected = [
        format!("build_failed:{build}"),
        format!("first_build:{pid}"),
        format!("first_review:{pid}"),
        format!("project_created:{pid}"),
        format!("signed_up:{ada_id}"),
    ];
    let found = keys().await?;
    for key in &expected {
        assert!(found.contains(key), "{key} in {found:?}");
    }
    assert!(found.iter().any(|k| k.starts_with("token_created:")), "{found:?}");
    assert_eq!(found.len(), expected.len() + 1, "nothing about staff: {found:?}");

    let unsent: Option<i64> =
        db::query!("SELECT count(*) FROM onboarding_events WHERE sent_at IS NULL").scalar().await?;
    assert_eq!(unsent, Some(0));
    let posted = http.recorded();
    assert_eq!(posted.len(), found.len());
    for (request, _) in &posted {
        assert_eq!(request.url(), HOOK);
        let body: serde_json::Value = request.json().unwrap();
        let text = body.to_string();
        assert!(!text.contains("Ada") && !text.contains("example.com"), "no personal data: {text}");
        assert!(body["summary"].is_string() && body["event"].is_string() && body["key"].is_string(), "{text}");
    }
    let failed = posted
        .iter()
        .map(|(r, _)| r.json::<serde_json::Value>().unwrap())
        .find(|b| b["event"] == "build_failed")
        .unwrap();
    assert_eq!(failed["subject"], "acme/pdfs");
    assert!(
        failed["summary"].as_str().unwrap().contains("failed (no_snapshots): the build had no snapshots"),
        "{failed}"
    );

    // Once only
    PostOnboardingEvents.dispatch().await?;
    assert_eq!(http.recorded().len(), posted.len());
    Ok(())
}

#[laravel::test(app = with_webhook)]
async fn someone_stuck_is_posted_once_and_a_refused_post_is_retried(_app: Application) -> laravel::Result<()> {
    // The webhook refuses the first post and takes the rest
    let http = client::fake().with(
        "hooks.visualci.test/*",
        client::sequence().push(client::response().status(503)).when_empty(client::response().json(json!({}))),
    );
    // Signed up an hour ago, no project
    let bo = person("Bo", "bo@example.com", false).await?;
    let bo_id = bo.id;
    db::query!("UPDATE users SET created_at = now() - interval '1 hour' WHERE id = {bo_id}").update().await?;
    // A project three hours old with no build
    let cleo = person("Cleo", "cleo@example.com", false).await?;
    let docs = organization("docs-co").await?;
    member(&docs, &cleo, "admin").await?;
    let site = project(&docs, "site").await?;
    let site_id = site.id;
    db::query!("UPDATE projects SET created_at = now() - interval '3 hours' WHERE id = {site_id}").update().await?;
    let docs_id = docs.id;

    // Signed up with GitLab an hour ago, no project: there's no GitHub App for them to install
    let dee = person("Dee", "dee@example.com", false).await?;
    let dee_id = dee.id;
    db::query!("UPDATE users SET created_at = now() - interval '1 hour' WHERE id = {dee_id}").update().await?;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({dee_id}, 'gitlab', '', '77', 'dee', now(), now())"
    )
    .insert()
    .await?;

    PostOnboardingEvents.dispatch().await?;
    let found = keys().await?;
    assert!(found.contains(&format!("stuck_no_project:{bo_id}")), "{found:?}");
    let dee_key = format!("stuck_no_project:{dee_id}");
    let dee_says: Option<String> =
        db::query!("SELECT summary FROM onboarding_events WHERE key = {dee_key}").scalar().await?;
    let dee_says = dee_says.expect("Dee is stuck too");
    assert!(dee_says.contains("signed in with GitLab") && !dee_says.contains("GitHub App"), "{dee_says}");
    assert!(found.contains(&format!("stuck_no_build:org:{docs_id}")), "{found:?}");
    assert!(!found.iter().any(|k| k.starts_with("project_created:")), "older than the window: {found:?}");
    let errors: Vec<String> = db::query!("SELECT last_error FROM onboarding_events WHERE sent_at IS NULL")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get::<String>("last_error"))
        .collect::<Result<_, _>>()?;
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("503") && !errors[0].contains("secret"), "{errors:?}");
    assert_eq!(http.recorded().len(), found.len());

    // The refused one goes on the next run, and nothing else again
    PostOnboardingEvents.dispatch().await?;
    let sent: Vec<serde_json::Value> = http.recorded().iter().map(|(r, _)| r.json().unwrap()).collect();
    assert_eq!(sent.len(), found.len() + 1);
    let unsent: Option<i64> =
        db::query!("SELECT count(*) FROM onboarding_events WHERE sent_at IS NULL").scalar().await?;
    assert_eq!(unsent, Some(0));
    let stuck = sent.iter().find(|b| b["event"] == "stuck_no_build").unwrap();
    assert_eq!(stuck["subject"], "docs-co");
    assert_eq!(
        stuck["summary"],
        "Stuck? docs-co has 1 project and no build yet: site (the first made 3 hours ago), no tokens, \
         not linked to a forge; nobody copied the setup prompt"
    );
    PostOnboardingEvents.dispatch().await?;
    assert_eq!(http.recorded().len(), sent.len(), "once only");
    Ok(())
}

#[laravel::test(app = with_webhook)]
async fn an_organization_stuck_with_several_projects_is_one_post(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("hooks.visualci.test/*", json!({}));
    // Three repositories linked at once, none built, and Dee copied the setup prompt (one of two members)
    let dee = person("Dee", "dee@example.com", false).await?;
    let many = organization("many-repos").await?;
    member(&many, &dee, "admin").await?;
    member(&many, &person("Fin", "fin@example.com", false).await?, "member").await?;
    app.post("/api/ui/me/prompt-copied").acting_as(&dee).await.assert_status(200);
    for (slug, hours) in [("app", 5), ("api", 4), ("docs", 3)] {
        let id = project(&many, slug).await?.id;
        if slug == "app" {
            db::query!(
                "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
                 VALUES ({id}, 'ci', 'hash-many', 'vci_', now(), now())"
            )
            .insert()
            .await?;
        }
        db::query!("UPDATE projects SET created_at = now() - make_interval(hours => {hours}::int) WHERE id = {id}")
            .update()
            .await?;
    }
    // An organization with one built project and one new empty project isn't stuck
    let eve = person("Eve", "eve@example.com", false).await?;
    let going = organization("going").await?;
    member(&going, &eve, "admin").await?;
    let built = project(&going, "built").await?.id;
    let empty = project(&going, "empty").await?.id;
    db::query!("UPDATE projects SET created_at = now() - interval '5 hours' WHERE id IN ({built}, {empty})")
        .update()
        .await?;
    db::query!(
        "INSERT INTO builds (pid, project_id, number, commit_sha, branch, state, created_at) \
         VALUES (gen_random_uuid(), {built}, 1, 'abc', 'main', 'completed', now() - interval '4 hours')"
    )
    .insert()
    .await?;

    PostOnboardingEvents.dispatch().await?;
    let stuck: Vec<serde_json::Value> = http
        .recorded()
        .iter()
        .map(|(r, _)| r.json::<serde_json::Value>().unwrap())
        .filter(|b| b["event"] == "stuck_no_build")
        .collect();
    assert_eq!(stuck.len(), 1, "one post for many-repos, none for going: {stuck:?}");
    assert_eq!(stuck[0]["subject"], "many-repos");
    assert_eq!(
        stuck[0]["summary"],
        format!(
            "Stuck? many-repos has 3 projects and no build yet: app, api, docs (the first made 5 hours ago), \
         1 token, not linked to a forge; the setup prompt copied by user:{}",
            dee.id
        )
    );

    // A fourth project later adds no second post
    let late = project(&many, "late").await?.id;
    db::query!("UPDATE projects SET created_at = now() - interval '3 hours 30 minutes' WHERE id = {late}")
        .update()
        .await?;
    let before = http.recorded().len();
    PostOnboardingEvents.dispatch().await?;
    assert_eq!(http.recorded().len(), before, "once per organization");
    Ok(())
}

/// Signed up with GitHub an hour ago, no project, and no GitHub App installation they can reach.
async fn stuck_on_github(name: &str, email: &str, github_id: &str) -> laravel::Result<app::models::User> {
    let user = person(name, email, false).await?;
    let id = user.id;
    db::query!("UPDATE users SET created_at = now() - interval '1 hour' WHERE id = {id}").update().await?;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'github', '', {github_id}, {name}, now(), now())"
    )
    .insert()
    .await?;
    Ok(user)
}

/// Users 22 and 23 stopped at the setup screen (26 Dec 2026), and the alert couldn't say whether they ever went to
/// GitHub. Install on GitHub is recorded once per person, and the stuck alert says which it was. Staff record nothing.
#[laravel::test(app = with_webhook)]
async fn the_stuck_alert_says_whether_install_on_github_was_clicked(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("hooks.visualci.test/*", json!({}));
    let eve = stuck_on_github("eve", "eve@example.com", "501").await?;
    let fay = stuck_on_github("fay", "fay@example.com", "502").await?;
    let staff = person("Sam", "sam@visualci.com", true).await?;
    for user in [&eve, &eve, &staff] {
        let r = app.get("/github/install").acting_as(user).await;
        r.assert_status(302);
        assert!(r.header("location").unwrap_or_default().starts_with("https://github.com/apps/"), "on to GitHub");
    }
    let clicks: Vec<String> = keys().await?.into_iter().filter(|k| k.starts_with("install_clicked:")).collect();
    assert_eq!(clicks, [format!("install_clicked:{}", eve.id)], "once, and never for staff");

    PostOnboardingEvents.dispatch().await?;
    let says = |id: i64| async move {
        let key = format!("stuck_no_project:{id}");
        db::query!("SELECT summary FROM onboarding_events WHERE key = {key}").scalar::<String>().await
    };
    let eve_says = says(eve.id).await?.expect("Eve is stuck");
    assert!(eve_says.contains("clicked Install on GitHub, then stopped on GitHub;"), "{eve_says}");
    let fay_says = says(fay.id).await?.expect("Fay is stuck");
    assert!(fay_says.contains("never clicked Install on GitHub;"), "{fay_says}");
    let posted: Vec<serde_json::Value> = http.recorded().iter().map(|(r, _)| r.json().unwrap()).collect();
    assert!(posted.iter().any(|b| b["event"] == "install_clicked" && b["subject"] == format!("user:{}", eve.id)));
    Ok(())
}

/// User 24 stopped at the setup screen without clicking Install either (30 Dec 2026), and nothing said what else they
/// did. The demo, the create form, the run-locally link and the setup prompt's copy are each recorded once per person,
/// and the stuck alert names them. Staff record nothing.
#[laravel::test(app = with_webhook)]
async fn the_stuck_alert_names_the_steps_taken_on_the_way(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("hooks.visualci.test/*", json!({}));
    let gil = stuck_on_github("gil", "gil@example.com", "601").await?;
    let hal = stuck_on_github("hal", "hal@example.com", "602").await?;
    let staff = person("Sam", "sam@visualci.com", true).await?;
    let demo = organization("visualci").await?;
    let demo_id = project(&demo, "demo").await?.id;
    db::query!("UPDATE projects SET public = true WHERE id = {demo_id}").update().await?;
    for user in [&gil, &gil, &staff] {
        let r = app.get("/cli/local").acting_as(user).await;
        r.assert_status(302);
        assert!(r.header("location").unwrap_or_default().ends_with("/docs/local/"), "on to the docs");
        app.post("/api/ui/me/create-form-opened").acting_as(user).await.assert_status(200);
        app.post("/api/ui/me/prompt-copied").acting_as(user).await.assert_status(200);
        app.get("/api/ui/orgs/visualci/projects/demo").acting_as(user).await.assert_status(200);
    }
    // Signed out, the link still goes on to the docs
    let r = app.get("/cli/local").await;
    r.assert_status(302);
    assert!(r.header("location").unwrap_or_default().ends_with("/docs/local/"));
    let mut steps: Vec<String> = keys()
        .await?
        .into_iter()
        .filter(|k| {
            ["demo_opened:", "create_form_opened:", "docs_opened:", "prompt_copied:"].iter().any(|p| k.starts_with(p))
        })
        .collect();
    steps.sort();
    let gil_id = gil.id;
    assert_eq!(
        steps,
        [
            format!("create_form_opened:{gil_id}"),
            format!("demo_opened:{gil_id}"),
            format!("docs_opened:{gil_id}"),
            format!("prompt_copied:{gil_id}")
        ],
        "once each, and never for staff"
    );

    PostOnboardingEvents.dispatch().await?;
    let says = |id: i64| async move {
        let key = format!("stuck_no_project:{id}");
        db::query!("SELECT summary FROM onboarding_events WHERE key = {key}").scalar::<String>().await
    };
    let gil_says = says(gil_id).await?.expect("Gil is stuck");
    assert!(
        gil_says.ends_with(
            "never clicked Install on GitHub; opened the create-project form, the demo build, the run-locally docs; \
             copied the setup prompt"
        ),
        "{gil_says}"
    );
    let hal_says = says(hal.id).await?.expect("Hal is stuck");
    assert!(
        hal_says.ends_with(
            "; never opened the demo build, the create-project form or the run-locally docs; never copied the setup prompt"
        ),
        "{hal_says}"
    );
    let posted: Vec<serde_json::Value> = http.recorded().iter().map(|(r, _)| r.json().unwrap()).collect();
    assert!(posted.iter().any(|b| b["event"] == "demo_opened" && b["subject"] == format!("user:{gil_id}")));
    Ok(())
}

/// User 25 installed the App, reached the repository picker and chose nothing (30 Dec 2026), and the stuck alert
/// couldn't say so. Where GitHub's setup redirect left someone is recorded, and the alert says it.
#[laravel::test(app = with_webhook)]
async fn the_stuck_alert_says_where_the_setup_page_left_them(app: Application) -> laravel::Result<()> {
    use app::onboarding::{SetupOutcome, setup_reached};
    let http = client::fake().with("hooks.visualci.test/*", json!({}));
    let ivy = stuck_on_github("ivy", "ivy@example.com", "701").await?;
    let jo = stuck_on_github("jo", "jo@example.com", "702").await?;
    // Back from the sign-in that lists her installations, while the listing runs: the waiting page
    let ivy_id = ivy.id;
    db::query!("UPDATE users SET github_sync_requested_at = now() WHERE id = {ivy_id}").update().await?;
    for _ in 0..2 {
        let r = app.get("/github/setup?installation_id=9&refreshed=1").acting_as(&ivy).await;
        r.assert_ok().assert_see("Finding your GitHub repositories");
    }
    setup_reached(jo.id, Some("9"), &SetupOutcome::SignInAgain).await;
    setup_reached(jo.id, Some("9"), &SetupOutcome::SetUp).await;

    PostOnboardingEvents.dispatch().await?;
    let says = |id: i64| async move {
        let key = format!("stuck_no_project:{id}");
        db::query!("SELECT summary FROM onboarding_events WHERE key = {key}").scalar::<String>().await
    };
    let ivy_says = says(ivy_id).await?.expect("Ivy is stuck");
    assert!(
        ivy_says.contains(", reached the GitHub App setup page: waited while their GitHub repositories were listed;"),
        "{ivy_says}"
    );
    let jo_says = says(jo.id).await?.expect("Jo is stuck");
    assert!(
        jo_says.contains(", installed the GitHub App and reached the repository picker; chose no repositories;"),
        "{jo_says}"
    );
    let posted: Vec<serde_json::Value> = http.recorded().iter().map(|(r, _)| r.json().unwrap()).collect();
    let listing: Vec<_> = posted.iter().filter(|b| b["key"] == format!("setup_listing:{ivy_id}")).collect();
    assert_eq!(listing.len(), 1, "once, however often the waiting page reloads");
    assert_eq!(listing[0]["subject"], format!("user:{ivy_id}"));
    Ok(())
}

/// The installation's post went out 5 seconds before user 25's set-up finished, saying "not set up yet" for good. It
/// waits 5 minutes for the set-up now, and one set up after it was posted gets a post saying so.
#[laravel::test(app = with_webhook)]
async fn an_installation_is_posted_once_set_up_or_corrected_after(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("hooks.visualci.test/*", json!({}));
    let kim = person("Kim", "kim@example.com", false).await?;
    let org = app::models::Organization::create_personal(&kim).await?;
    for (id, set_up) in [("77", false), ("78", true)] {
        let org_id = set_up.then_some(org.id);
        db::query!(
            "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id) \
             VALUES ({id}, '801', 'kim', 'User', {org_id})"
        )
        .insert()
        .await?;
    }
    let installed = || async {
        let keys = keys().await?;
        Ok::<_, laravel::Error>(keys.into_iter().filter(|k| k.starts_with("app_")).collect::<Vec<_>>())
    };
    PostOnboardingEvents.dispatch().await?;
    let found = installed().await?;
    assert_eq!(found.len(), 1, "only the one set up: {found:?}");
    assert!(found[0].starts_with("app_installed:78:"), "{found:?}");

    // Still not set up after 5 minutes: posted as it is
    db::query!(
        "UPDATE github_installations SET created_at = now() - interval '6 minutes' WHERE installation_id = '77'"
    )
    .update()
    .await?;
    PostOnboardingEvents.dispatch().await?;
    let summary: Option<String> =
        db::query!("SELECT summary FROM onboarding_events WHERE key LIKE 'app_installed:77:%'").scalar().await?;
    assert!(summary.expect("posted").ends_with(", not set up yet"));
    // Set up later: one post saying so
    let org_id = org.id;
    for _ in 0..2 {
        db::query!(
            "UPDATE github_installations SET organization_id = {org_id}, updated_at = now() WHERE installation_id = '77'"
        )
        .update()
        .await?;
        PostOnboardingEvents.dispatch().await?;
    }
    let corrected: Option<String> = db::query!(
        "SELECT summary FROM onboarding_events WHERE kind = 'app_set_up' AND key = 'app_set_up:77:' || {org_id}"
    )
    .scalar()
    .await?;
    assert_eq!(corrected.as_deref(), Some(format!("GitHub App installation 77 now set up for {}", org.slug).as_str()));
    let corrections = installed().await?.into_iter().filter(|k| k.starts_with("app_set_up:")).count();
    assert_eq!(corrections, 1, "none for 78, posted as set up");
    Ok(())
}
