//! Emails: every kind renders; the outbox queues once per dedupe key and recipient, respects people's choices, and
//! sends through Postmark (faked), keeping a failed send pending for the next run.

use app::models::User;
use app::notify::{self, Kind, To, outbox};
use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;

#[test]
fn every_email_renders() {
    let about = notify::About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.test" };
    for (label, kind) in notify::render::samples() {
        let r = notify::render(&kind, &about);
        assert!(!r.subject.is_empty() && !r.text.is_empty() && r.html.contains("<"), "{label}");
    }
    write_the_emails_for_visualcis_own_review();
}

/// The credit override's reminder asks for a reply in its body, so it doesn't repeat it as a footer; the others do.
#[test]
fn the_credit_override_reminder_asks_for_a_reply_once() {
    let about = notify::About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.test" };
    for (label, kind) in notify::render::samples() {
        let r = notify::render(&kind, &about);
        let footer = !matches!(kind, Kind::CreditOverrideEnding { .. });
        for (part, body) in [("text", &r.text), ("html", &r.html)] {
            assert_eq!(body.contains("Questions? Reply to this email."), footer, "{label}, {part}");
        }
    }
}

/// A paragraph that starts with words someone wrote (here the name of who changed the approvers) can spell a `link:`
/// paragraph: only a link to the app's own pages is drawn, and anything else stays plain text.
#[test]
fn a_paragraph_link_goes_only_to_the_apps_own_pages() {
    let about = notify::About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.test" };
    let by =
        |by: &str| Kind::ApprovalChanged { project: "web".into(), can_review: false, by: by.into(), who: "Ada".into() };
    for url in ["javascript:alert(1)", "https://evil.example/acme", "https://app.visualci.test.evil.example/x"] {
        let r = notify::render(&by(&format!("link:[Open]({url})")), &about);
        assert!(!r.html.contains(&format!("href=\"{url}")), "{url}: {}", r.html);
        assert!(r.html.contains("link:[Open]("), "{url} stays plain text: {}", r.html);
    }
    let r = notify::render(&by("link:[Open](https://app.visualci.test/acme/web)"), &about);
    assert!(
        r.html.contains("<a href=\"https://app.visualci.test/acme/web\" style=\"color:#2563eb\">Open</a>"),
        "{}",
        r.html
    );
}

/// With `VISUALCI_EMAIL_SNAPSHOTS=<dir>` (VisualCI's own CI), every email as HTML and text, for its visual job.
fn write_the_emails_for_visualcis_own_review() {
    let Ok(dir) = std::env::var("VISUALCI_EMAIL_SNAPSHOTS") else { return };
    let dir = std::path::Path::new(&dir);
    std::fs::create_dir_all(dir).expect("making the email snapshot folder");
    let about = notify::About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.com" };
    for (_, kind) in notify::render::samples() {
        let r = notify::render(&kind, &about);
        let name = format!("{}-{}", kind.name(), slug(&r.subject));
        std::fs::write(dir.join(format!("{name}.html")), &r.html).expect("writing an email's HTML");
        std::fs::write(dir.join(format!("{name}.txt")), format!("Subject: {}\n\n{}", r.subject, r.text))
            .expect("writing an email's text");
    }
}

/// The first six words of a subject, lowercased and joined with dashes.
fn slug(s: &str) -> String {
    let s: String = s.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).take(6).collect::<Vec<_>>().join("-")
}

async fn org_with_admins() -> laravel::Result<(i64, User, User)> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .expect("an id");
    let ada = app::testing::fixtures::user("Ada", "ada@example.com").await?;
    let bea = app::testing::fixtures::user("Bea", "bea@example.com").await?;
    for u in [ada.id, bea.id] {
        db::query!(
            "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
             VALUES ({org}, {u}, 'admin', 'created', now(), now())"
        )
        .insert()
        .await?;
    }
    Ok((org, ada, bea))
}

fn postmark() -> Application {
    app::testing::configure().with_env("VISUALCI_POSTMARK_SERVER_TOKEN", "test-token").create()
}

#[laravel::test(app = postmark)]
async fn the_outbox_queues_once_respects_choices_and_sends(_app: Application) -> laravel::Result<()> {
    let (org, _ada, bea) = org_with_admins().await?;
    let bea_id = bea.id;
    db::query!("UPDATE users SET email_low_credits = false WHERE id = {bea_id}").update().await?;
    let low = Kind::CreditsLow {
        pool: false,
        percent: 80,
        left: 200_000,
        total: 1_000_000,
        renews: "1 January 2027".into(),
        next: "1 January 2027".into(),
    };
    let postmark = client::fake().with("api.postmarkapp.com/*", json!({ "MessageID": "x" }));
    // Only Ada: Bea turned low-credit warnings off. The delivery job runs at once in tests (sync queue).
    assert_eq!(notify::queue(&low, To::Billing(org), None, "credits_low:80:2026-12").await?, 1);
    assert_eq!(notify::queue(&low, To::Billing(org), None, "credits_low:80:2026-12").await?, 0, "once per period");
    postmark.assert_sent_count(1);
    let sent: Option<String> =
        db::query!("SELECT state FROM emails WHERE recipient = 'ada@example.com'").scalar().await?;
    assert_eq!(sent.as_deref(), Some("sent"));
    Ok(())
}

#[laravel::test(app = postmark)]
async fn a_failed_send_stays_pending_for_the_next_run(_app: Application) -> laravel::Result<()> {
    let (org, _ada, _bea) = org_with_admins().await?;
    let _postmark =
        client::fake().with("api.postmarkapp.com/*", client::response().status(500).json(json!({ "Message": "down" })));
    notify::queue(&Kind::RemovedFromOrg, To::Admins(org), None, "removed:1").await?;
    let rows = db::query!("SELECT state, attempts, last_error FROM emails ORDER BY id").select().await?;
    assert_eq!(rows.len(), 2);
    for r in rows {
        assert_eq!(r.try_get::<String>("state")?, "pending");
        assert_eq!(r.try_get::<i32>("attempts")?, 1);
        assert!(r.try_get::<String>("last_error")?.contains("down"));
    }
    assert!(outbox::oldest_unsent_seconds().await? >= 0);
    assert_eq!(outbox::failed_unresolved_count().await?, 0, "pending, not failed, after one attempt");
    Ok(())
}

#[laravel::test(app = postmark)]
async fn claims_are_per_email_and_attempts_end_at_five(_app: Application) -> laravel::Result<()> {
    let postmark = client::fake().with("api.postmarkapp.com/*", json!({ "MessageID": "x" }));
    // A run that crashed during its fifth attempt, half an hour ago: failed, not sent a sixth time.
    db::query!(
        "INSERT INTO emails (kind, dedupe_key, recipient, data, attempts, claimed_at) \
         VALUES ('removed_from_org', 'crashed', 'ada@example.com', '\"RemovedFromOrg\"', 5, now() - interval '31 minutes')"
    )
    .insert()
    .await?;
    // Another run is sending this one right now: left alone.
    db::query!(
        "INSERT INTO emails (kind, dedupe_key, recipient, data, attempts, claimed_at) \
         VALUES ('removed_from_org', 'in-flight', 'bea@example.com', '\"RemovedFromOrg\"', 1, now() - interval '6 minutes')"
    )
    .insert()
    .await?;
    let config = app::config::Postmark {
        token: Some("test-token".into()),
        webhook_secret: None,
        from: "VisualCI <support@visualci.com>".into(),
        reply_to: "support@visualci.com".into(),
    };
    assert_eq!(outbox::deliver(&config, "https://app.visualci.com").await?, 0);
    postmark.assert_nothing_sent();
    let state = |key: &'static str| async move {
        db::query!("SELECT state FROM emails WHERE dedupe_key = {key}").scalar::<String>().await
    };
    assert_eq!(state("crashed").await?.as_deref(), Some("failed"));
    assert_eq!(state("in-flight").await?.as_deref(), Some("pending"));
    Ok(())
}

/// An organization of Ada's, with a project made `hours` ago (and a build when `built`).
async fn linked(ada: i64, slug: &str, hours: i32, built: bool) -> laravel::Result<i64> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), {slug}, {slug}, now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .expect("an id");
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {ada}, 'admin', 'created', now(), now())"
    )
    .insert()
    .await?;
    let project: i64 = db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', now() - make_interval(hours => {hours}::int), now()) RETURNING id"
    )
    .scalar()
    .await?
    .expect("an id");
    if built {
        db::query!(
            "INSERT INTO builds (pid, project_id, number, mode, branch, commit_sha, state, created_at, updated_at) \
             VALUES (gen_random_uuid(), {project}, 1, 'ci', 'main', 'c1', 'completed', now(), now())"
        )
        .insert()
        .await?;
    }
    Ok(org)
}

#[laravel::test(app = postmark)]
async fn a_day_after_linking_projects_with_no_build_the_admins_get_the_next_step_once(
    _app: Application,
) -> laravel::Result<()> {
    let postmark = client::fake().with("api.postmarkapp.com/*", json!({ "MessageID": "x" }));
    let (acme, ada, _bea) = org_with_admins().await?;
    for (slug, hours) in [("web", 26), ("api", 25)] {
        db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, created_at, updated_at) \
             VALUES (gen_random_uuid(), {acme}, {slug}, {slug}, now() - make_interval(hours => {hours}::int), now())"
        )
        .insert()
        .await?;
    }
    // Not yet (an hour old), not any more (a week old), and not with a build
    linked(ada.id, "fresh", 1, false).await?;
    linked(ada.id, "old", 24 * 7, false).await?;
    linked(ada.id, "built", 25, true).await?;

    assert_eq!(notify::first_build::queue_due().await?, 2, "Acme's two admins");
    assert_eq!(notify::first_build::queue_due().await?, 0, "once per organization");
    postmark.assert_sent_count(2);
    let kinds: Vec<String> = db::query!("SELECT DISTINCT kind FROM emails")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get::<String>("kind").unwrap_or_default())
        .collect();
    assert_eq!(kinds, ["first_build_waiting"]);

    let about = notify::About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.com" };
    let kind = Kind::FirstBuildWaiting { projects: vec!["web".into(), "api".into()], more: 0 };
    let email = notify::render(&kind, &about);
    assert_eq!(email.subject, "Next step for Acme: a first build in CI");
    assert!(email.text.contains("You linked web and api to VisualCI"), "{}", email.text);
    assert!(email.text.contains(notify::render::AGENT_PROMPT), "{}", email.text);
    assert!(email.text.contains("Open Acme: https://app.visualci.com/acme"), "{}", email.text);
    Ok(())
}
