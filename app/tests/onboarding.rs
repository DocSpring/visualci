//! Onboarding events (`app::onboarding`): each step an outside organization takes is posted to the team's webhook
//! once, with no one's name or email in it; staff organizations send nothing; someone stuck is posted once.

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

    PostOnboardingEvents.dispatch().await?;
    let found = keys().await?;
    assert!(found.contains(&format!("stuck_no_project:{bo_id}")), "{found:?}");
    assert!(found.contains(&format!("stuck_no_build:{site_id}")), "{found:?}");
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
    assert_eq!(stuck["subject"], "docs-co/site");
    assert!(stuck["summary"].as_str().unwrap().contains("3 hours old with no build, 0 token(s)"), "{stuck}");
    PostOnboardingEvents.dispatch().await?;
    assert_eq!(http.recorded().len(), sent.len(), "once only");
    Ok(())
}
