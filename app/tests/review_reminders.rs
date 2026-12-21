//! Review reminders (`notify::review_reminders`, sc-12356): a build whose changes have waited 15 minutes for a review is
//! named to the people who can approve it, by email (each can turn it off; one a day per person, naming every build
//! that waits for them) and in the project's Slack channel (once in 24 hours per pull request), and never for a build that was reviewed, approved on its own, replaced or closed,
//! a merge queue's, or in a project with reminders off. A Slack post that fails is tried again, and the emails go
//! anyway.

use std::sync::{Arc, Mutex};

use app::domain::projects::{self, SettingsChange};
use app::jobs::project_webhooks::deliver;
use app::models::{Organization, Project, User};
use app::notify::review_reminders::{self, queue_due};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

use crate::project_webhooks::endpoint;

/// The app with reminders for builds finished any time: the cutoff is far back, so a build the tests made minutes
/// ago is never before it (the test database's own launch time is when its migrations ran, often moments earlier).
fn reminding() -> Application {
    app::testing::configure().with_envs([("VISUALCI_REVIEW_REMINDERS_SINCE", "2000-01-01T00:00:00Z")]).create()
}

/// The app with the cutoff set after every build the tests make.
fn cut_off() -> Application {
    app::testing::configure().with_envs([("VISUALCI_REVIEW_REMINDERS_SINCE", "2100-01-01T00:00:00Z")]).create()
}

/// An organization with a project and its people: Ada (Write), Bea (Admin) and Rex (read-only).
struct Team {
    org: Organization,
    project: Project,
    ada: User,
    bea: User,
}

async fn person(org: &Organization, name: &str, role: &str) -> laravel::Result<User> {
    let email = format!("{}@{}.example.com", name.to_lowercase(), org.slug);
    let user = app::testing::fixtures::user(name, &email).await?;
    fixtures::member(org, &user, role).await?;
    Ok(user)
}

async fn team() -> laravel::Result<Team> {
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "web").await?;
    let ada = person(&org, "Ada", "member").await?;
    let bea = person(&org, "Bea", "admin").await?;
    person(&org, "Rex", "read").await?;
    Ok(Team { org, project, ada, bea })
}

/// A CI build of the default suite that finished `minutes` ago with three changes waiting for review.
async fn waiting(project: &Project, number: i32, branch: &str, pr: Option<i32>, minutes: i32) -> laravel::Result<i64> {
    let id = project.id;
    let stats = serde_json::json!({
        "total": 5, "unchanged": 2, "changed": 2, "added": 1, "removed": 0, "ignored": 0, "failed": 0, "pending": 0,
    });
    let commit = format!("c{number}");
    let build: Option<i64> = db::query!(
        "INSERT INTO builds (pid, project_id, number, mode, branch, pr_number, commit_sha, state, conclusion, \
           review_state, stats, completed_at, created_at, updated_at) \
         VALUES (gen_random_uuid(), {id}, {number}, 'ci', {branch}, {pr}, {commit}, 'completed', 'changes', 'pending', \
           {stats}, now() - make_interval(mins => {minutes}::int), now() - make_interval(mins => {minutes}::int), now()) \
         RETURNING id"
    )
    .scalar()
    .await?;
    Ok(build.expect("a build id"))
}

/// Who the reminders were emailed to, and the build each names, in address order.
async fn emailed() -> laravel::Result<Vec<(String, i64)>> {
    let rows = db::query!(
        "SELECT recipient, (data->'ReviewWaiting'->>'build_number')::bigint AS build FROM emails \
         WHERE kind = 'review_waiting' ORDER BY recipient, id"
    )
    .select()
    .await?;
    rows.iter().map(|r| Ok((r.try_get::<String>("recipient")?, r.try_get::<i64>("build")?))).collect()
}

fn slack(url: &str) -> SettingsChange {
    SettingsChange { slack_webhook_url: Some(url.to_string()), ..SettingsChange::default() }
}

#[laravel::test(app = reminding)]
async fn after_15_minutes_the_people_who_can_approve_are_emailed_once(_app: Application) -> laravel::Result<()> {
    let t = team().await?;
    // Cy can't approve here (the project's "can't approve" list) and Di turned these emails off
    let cy = person(&t.org, "Cy", "member").await?;
    let di = person(&t.org, "Di", "member").await?;
    let (pid, cy_id, di_id) = (t.project.id, cy.id, di.id);
    db::query!("INSERT INTO approval_rules (project_id, list, user_id) VALUES ({pid}, 'blocked', {cy_id})")
        .insert()
        .await?;
    db::query!("UPDATE users SET email_review_waiting = false WHERE id = {di_id}").update().await?;

    let build = waiting(&t.project, 4, "checkout", Some(42), 10).await?;
    assert_eq!(queue_due().await?, 0, "not before 15 minutes");
    db::query!("UPDATE builds SET completed_at = now() - interval '16 minutes' WHERE id = {build}").update().await?;
    assert_eq!(queue_due().await?, 1);
    assert_eq!(queue_due().await?, 0, "once");
    assert_eq!(emailed().await?, [(t.ada.email.clone(), 4), (t.bea.email.clone(), 4)]);

    // What it says, and where it links
    let about = app::notify::About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.test" };
    let data: serde_json::Value =
        db::query!("SELECT data FROM emails WHERE kind = 'review_waiting' LIMIT 1").scalar().await?.expect("an email");
    let kind: app::notify::Kind = serde_json::from_value(data)?;
    let email = app::notify::render(&kind, &about);
    assert_eq!(email.subject, "3 changes wait for your review in acme/web, pull request #42");
    assert!(email.text.contains("Review the build: https://app.visualci.test/acme/web/builds/4"), "{}", email.text);
    assert!(email.text.contains("for pull request #42 (checkout), finished on "), "{}", email.text);
    assert!(
        email.text.contains("It comes at most once a day, naming every build that waits for you in Acme."),
        "{}",
        email.text
    );
    // A build with no pull request counts by its branch, and says so
    let branch = app::notify::Kind::ReviewWaiting {
        project: "web".into(),
        build_number: 5,
        branch: "main".into(),
        pr_number: None,
        changes: 1,
        since: "11 December 2026 at 14:05 UTC".into(),
        more: vec![],
    };
    let email = app::notify::render(&branch, &about);
    assert_eq!(email.subject, "1 change waits for your review in acme/web, main");
    assert!(email.text.contains("for the main branch, finished on "), "{}", email.text);

    assert_eq!(kind.preference(), Some(app::notify::Preference::ReviewWaiting));
    assert_eq!(review_reminders::reviewers(&t.project).await?, [t.ada.id, t.bea.id, di.id]);
    Ok(())
}

#[laravel::test(app = reminding)]
async fn reviewed_approved_replaced_closed_and_old_builds_get_none(_app: Application) -> laravel::Result<()> {
    let t = team().await?;
    let p = &t.project;
    let (url, got) = endpoint(Arc::new(Mutex::new(200))).await;
    projects::change_settings(p.clone(), None, slack(&url)).await?.unwrap();
    for (number, state) in [(1, "approved"), (2, "auto_approved"), (3, "rejected"), (4, "closed")] {
        let b = waiting(p, number, &format!("reviewed-{number}"), None, 30).await?;
        db::query!("UPDATE builds SET review_state = {state} WHERE id = {b}").update().await?;
    }
    // A local run waits only for its own person
    let local = waiting(p, 5, "local", None, 30).await?;
    db::query!("UPDATE builds SET mode = 'local' WHERE id = {local}").update().await?;
    // Finished four days ago: before the look back, as on the day this ships
    waiting(p, 6, "old", None, 4 * 24 * 60).await?;
    // Replaced by a newer build of its suite that was approved, and one followed by a rerun of its failed jobs
    waiting(p, 7, "pushed", Some(8), 40).await?;
    let newer = waiting(p, 8, "pushed", Some(8), 20).await?;
    db::query!("UPDATE builds SET review_state = 'approved' WHERE id = {newer}").update().await?;
    let first = waiting(p, 9, "rerun", None, 31).await?;
    db::query!("UPDATE builds SET review_state = 'approved' WHERE id = {first}").update().await?;
    let rerun = waiting(p, 10, "rerun", None, 30).await?;
    db::query!("UPDATE builds SET covered_by_build_id = {first} WHERE id = {rerun}").update().await?;
    // A newer push still processing: wait for its build, which replaces this one
    waiting(p, 11, "processing", None, 30).await?;
    let pid = p.id;
    db::query!(
        "INSERT INTO builds (pid, project_id, number, mode, branch, commit_sha, state, created_at, updated_at) \
         VALUES (gen_random_uuid(), {pid}, 12, 'ci', 'processing', 'c12', 'processing', now(), now())"
    )
    .insert()
    .await?;
    assert_eq!(queue_due().await?, 0);

    // Reminders off for the project: no email and no Slack, though this build waits
    let off = SettingsChange { review_reminders: Some(false), ..SettingsChange::default() };
    let p = projects::change_settings(p.clone(), None, off).await?.unwrap();
    assert!(!p.review_reminders);
    waiting(&p, 13, "waiting", Some(13), 30).await?;
    assert_eq!(queue_due().await?, 0);
    let deliveries: i64 = db::query!("SELECT COUNT(*) FROM webhook_deliveries").scalar().await?.unwrap_or(0);
    assert_eq!((emailed().await?.len(), deliveries), (0, 0));
    assert!(got.lock().unwrap().is_empty());
    // On again: it's due
    let on = SettingsChange { review_reminders: Some(true), ..SettingsChange::default() };
    projects::change_settings(p, None, on).await?.unwrap();
    assert_eq!(queue_due().await?, 1);
    Ok(())
}

#[laravel::test(app = reminding)]
async fn one_slack_post_per_pull_request_and_one_email_per_person_a_day(_app: Application) -> laravel::Result<()> {
    let t = team().await?;
    let p = &t.project;
    // Pushed twice before anyone looked: the newer build replaced the older
    waiting(p, 1, "feat", Some(5), 50).await?;
    let newest = waiting(p, 2, "feat", Some(5), 20).await?;
    // Another pull request, and a branch with none, each get their own post
    waiting(p, 3, "other", Some(6), 20).await?;
    waiting(p, 4, "main", None, 20).await?;
    assert_eq!(queue_due().await?, 3);
    let named: Option<i64> =
        db::query!("SELECT build_id FROM review_reminders WHERE about LIKE '%:pr-5'").scalar().await?;
    assert_eq!(named, Some(newest));
    // The branch with no pull request is keyed by its branch
    let pid = p.id;
    let main: Option<String> =
        db::query!("SELECT about FROM review_reminders WHERE project_id = {pid} AND about LIKE '%:branch-%'")
            .scalar()
            .await?;
    assert_eq!(main, Some(format!("{pid}:branch-main")));
    // One email each, naming the newest build of each, newest first
    assert_eq!(emailed().await?, [(t.ada.email.clone(), 4), (t.bea.email.clone(), 4)]);
    let named = named_in(&t.ada.email).await?;
    assert_eq!(named, [vec![4, 3, 2]]);
    let about = app::notify::About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.test" };
    let data: serde_json::Value =
        db::query!("SELECT data FROM emails WHERE kind = 'review_waiting' LIMIT 1").scalar().await?.expect("an email");
    let email = app::notify::render(&serde_json::from_value(data)?, &about);
    assert_eq!(email.subject, "3 builds wait for your review in acme");
    assert!(
        email.text.contains("Build #3 of acme/web, pull request #6 (other): 3 changes, finished on "),
        "{}",
        email.text
    );
    assert!(email.text.contains(" UTC. https://app.visualci.test/acme/web/builds/3\n"), "{}", email.text);
    // Each build's number links to it in the HTML
    let link =
        "<a href=\"https://app.visualci.test/acme/web/builds/3\" style=\"color:#2563eb\">Build #3</a> of acme/web";
    assert!(email.html.contains(link), "{}", email.html);
    assert!(
        email.text.contains("Review the newest build: https://app.visualci.test/acme/web/builds/4"),
        "{}",
        email.text
    );

    // Pushed again after the reminder: the new build waits too, but the pull request and its people heard lately
    let pushed = waiting(p, 5, "feat", Some(5), 16).await?;
    assert_eq!(queue_due().await?, 0);
    assert_eq!(emailed().await?.len(), 2, "two people, one email each");

    // 24 hours, not a calendar day: 23 hours after, still none; 25 hours after, the newest build's post, and an email
    // naming what still waits
    for hours in [23, 25] {
        db::query!(
            "UPDATE review_reminders SET created_at = now() - make_interval(hours => {hours}::int) \
             WHERE about LIKE '%:pr-5'"
        )
        .update()
        .await?;
        db::query!("UPDATE emails SET created_at = now() - make_interval(hours => {hours}::int)").update().await?;
        assert_eq!(queue_due().await?, usize::from(hours == 25), "{hours} hours later");
    }
    let latest: Option<i64> =
        db::query!("SELECT build_id FROM review_reminders WHERE about LIKE '%:pr-5' ORDER BY id DESC LIMIT 1")
            .scalar()
            .await?;
    assert_eq!(latest, Some(pushed));
    assert_eq!(named_in(&t.ada.email).await?, [vec![4, 3, 2], vec![5, 4, 3]]);
    Ok(())
}

/// Each email to this address, oldest first: the builds it names, newest first.
async fn named_in(to: &str) -> laravel::Result<Vec<Vec<i64>>> {
    let rows: Vec<serde_json::Value> =
        db::query!("SELECT data FROM emails WHERE kind = 'review_waiting' AND recipient = {to} ORDER BY id")
            .select_as()
            .await?;
    Ok(rows
        .iter()
        .map(|d| {
            let w = &d["ReviewWaiting"];
            let more = w["more"].as_array().cloned().unwrap_or_default();
            std::iter::once(w["build_number"].as_i64().unwrap_or(0))
                .chain(more.iter().map(|m| m["build_number"].as_i64().unwrap_or(0)))
                .collect()
        })
        .collect())
}

/// A build whose newer push failed still waits: the failed build asks nobody for a review, so the email names the
/// older one.
#[laravel::test(app = reminding)]
async fn a_newer_build_that_failed_leaves_the_older_one_waiting(_app: Application) -> laravel::Result<()> {
    let t = team().await?;
    let p = &t.project;
    waiting(p, 1, "feat", Some(5), 30).await?;
    let failed = waiting(p, 2, "feat", Some(5), 20).await?;
    db::query!("UPDATE builds SET conclusion = 'failed', review_state = 'none' WHERE id = {failed}").update().await?;
    assert_eq!(queue_due().await?, 1);
    assert_eq!(named_in(&t.ada.email).await?, [vec![1]]);
    Ok(())
}

#[laravel::test(app = reminding)]
async fn slack_gets_the_reminder_and_a_failed_post_is_tried_again_without_holding_up_email(
    _app: Application,
) -> laravel::Result<()> {
    Box::pin(slack_posts()).await
}

async fn slack_posts() -> laravel::Result<()> {
    let t = team().await?;
    let status = Arc::new(Mutex::new(500));
    let (url, got) = endpoint(status.clone()).await;
    let p = projects::change_settings(t.project.clone(), None, slack(&url)).await?.unwrap();
    waiting(&p, 9, "checkout", Some(42), 20).await?;
    // Slack refuses the first post (queued and tried at once: tests run jobs inline)
    assert_eq!(queue_due().await?, 1);
    assert_eq!(got.lock().unwrap().len(), 1);
    let pid = p.id;
    let row = db::query!(
        "SELECT state, attempts, response_status FROM webhook_deliveries WHERE project_id = {pid} \
         AND event = 'slack.review_waiting'"
    )
    .select_one()
    .await?
    .expect("the Slack delivery");
    assert_eq!(
        (
            row.try_get::<String>("state")?,
            row.try_get::<i32>("attempts")?,
            row.try_get::<Option<i32>>("response_status")?
        ),
        ("pending".to_string(), 1, Some(500))
    );
    // The emails are queued all the same
    assert_eq!(emailed().await?.len(), 2);

    // Tried again when it's due, and Slack takes it
    *status.lock().unwrap() = 200;
    db::query!("UPDATE webhook_deliveries SET due_at = now() WHERE project_id = {pid}").update().await?;
    assert_eq!(deliver().await?, 1);
    let posts = got.lock().unwrap().clone();
    assert_eq!(posts.len(), 2);
    let body = posts[1].json();
    let org = &t.org.slug;
    assert_eq!(
        body["text"],
        format!("{org}/web: 3 changes wait for review in pull request #42 (checkout), build #9").as_str()
    );
    let button = &body["blocks"][1]["elements"][0];
    assert_eq!(button["text"]["text"], "Review the build");
    assert!(button["url"].as_str().unwrap().ends_with(&format!("/{org}/web/builds/9")), "{button}");
    assert_eq!(posts[1].header("x-visualci-signature-256"), "", "Slack's posts aren't signed");

    // Once in 24 hours: nothing more to post, and the settings show the last post
    assert_eq!(queue_due().await?, 0);
    deliver().await?;
    assert_eq!(got.lock().unwrap().len(), 2);
    let settings = serde_json::to_value(projects::Settings::of(&Project::find_or_fail(pid).await?).await?)?;
    assert_eq!(settings["slack_webhook"]["last_delivery"]["state"], "sent");
    assert_eq!(settings["webhook"], serde_json::Value::Null, "the project's own webhook isn't set");

    // A post Slack keeps refusing fails after its fifth attempt
    *status.lock().unwrap() = 404;
    waiting(&p, 10, "other", Some(43), 20).await?;
    assert_eq!(queue_due().await?, 1);
    db::query!(
        "UPDATE webhook_deliveries SET attempts = 4, due_at = now() WHERE project_id = {pid} AND state = 'pending'"
    )
    .update()
    .await?;
    deliver().await?;
    let failed: i64 = db::query!(
        "SELECT COUNT(*) FROM webhook_deliveries WHERE project_id = {pid} AND state = 'failed' AND response_status = 404"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(failed, 1);
    Ok(())
}

#[laravel::test(app = reminding)]
async fn the_slack_url_is_checked_stored_encrypted_and_never_shown(_app: Application) -> laravel::Result<()> {
    let t = team().await?;
    let url = "https://hooks.slack.com/services/T0000/B0000/abcdefghWXYZ";
    let refused = projects::change_settings(t.project.clone(), None, slack("ftp://hooks.slack.com/x")).await?;
    assert!(refused.unwrap_err().contains("the Slack webhook URL must start with https://"));
    // A Slack URL that won't do refuses the whole change
    let both = SettingsChange { review_reminders: Some(false), ..slack("not a url") };
    assert!(projects::change_settings(t.project.clone(), None, both).await?.is_err());
    assert!(Project::find_or_fail(t.project.id).await?.review_reminders);

    for refused in [
        "https://hooks.slack.com:8443/services/T0000/B0000/abcd",
        "https://hooks.slack.com/services/T0000/B0000/abcd?channel=general",
        "https://user@hooks.slack.com/services/T0000/B0000/abcd",
    ] {
        let why = projects::change_settings(t.project.clone(), None, slack(refused)).await?.unwrap_err();
        assert!(why.starts_with("the Slack webhook URL"), "{refused}: {why}");
    }
    let p = projects::change_settings(t.project.clone(), None, slack(url)).await?.unwrap();
    let sealed = p.slack_webhook_enc.clone().expect("stored");
    assert!(!sealed.contains("abcdefgh"), "encrypted");
    let settings = serde_json::to_value(projects::Settings::of(&p).await?)?;
    assert_eq!(settings["slack_webhook"]["url_ends_with"], "WXYZ");
    assert_eq!(settings["review_reminders"], true);
    assert!(!settings.to_string().contains("abcdefgh"), "the URL is never shown");
    // Someone outside the project sees neither
    let public = serde_json::to_value(projects::Settings::shown_to(&p, false).await?)?;
    assert_eq!(public["slack_webhook"], serde_json::Value::Null);

    let p = projects::change_settings(p, None, slack("")).await?.unwrap();
    assert_eq!(p.slack_webhook_enc, None);
    Ok(())
}

#[laravel::test(app = reminding)]
async fn merge_queue_builds_never_remind(_app: Application) -> laravel::Result<()> {
    let t = team().await?;
    let p = &t.project;
    let queue = format!("gh-readonly-queue/main/pr-7-{}", "a".repeat(40));
    let queued = waiting(p, 1, &queue, None, 30).await?;
    // A build with a snapshot settled by composition is a merge queue's too, whatever its branch says
    let composed = waiting(p, 2, "composed", None, 30).await?;
    let meta = serde_json::json!({ "composed_prs": [7, 8] });
    db::query!(
        "INSERT INTO snapshots (pid, build_id, name, kind, state, source_fingerprint, meta) \
         VALUES (gen_random_uuid(), {composed}, 'web/home', 'image', 'changed', 'f', {meta})"
    )
    .insert()
    .await?;
    assert_eq!(queue_due().await?, 0);
    // Even asked directly
    let build = app::models::Build::find_or_fail(queued).await?;
    assert!(!review_reminders::remind(&build).await?);
    assert_eq!(emailed().await?.len(), 0);
    Ok(())
}

#[laravel::test(app = reminding)]
async fn a_build_approved_after_the_look_gets_no_reminder(_app: Application) -> laravel::Result<()> {
    let t = team().await?;
    let id = waiting(&t.project, 3, "feat", Some(9), 30).await?;
    // The run read it while it waited; it's approved before the reminder is recorded
    let read = app::models::Build::find_or_fail(id).await?;
    db::query!("UPDATE builds SET review_state = 'approved' WHERE id = {id}").update().await?;
    assert!(!review_reminders::remind(&read).await?);
    // And one replaced by a newer push in that moment
    let id = waiting(&t.project, 4, "other", Some(10), 30).await?;
    let read = app::models::Build::find_or_fail(id).await?;
    waiting(&t.project, 5, "other", Some(10), 1).await?;
    assert!(!review_reminders::remind(&read).await?);
    let reminders: i64 = db::query!("SELECT COUNT(*) FROM review_reminders").scalar().await?.unwrap_or(0);
    assert_eq!((reminders, emailed().await?.len()), (0, 0));
    Ok(())
}

/// Unset, the cutoff is when reminders arrived on this database (its migration), and never before their launch: the
/// builds already waiting then never get one, on our servers or on one upgraded later.
#[laravel::test]
async fn builds_that_finished_before_reminders_arrived_get_none(_app: Application) -> laravel::Result<()> {
    let t = team().await?;
    let p = &t.project;
    // Upgraded 20 minutes ago: a build that finished 30 minutes ago was already waiting; one 16 minutes ago is due
    db::query!("UPDATE review_reminders_started SET started_at = now() - interval '20 minutes'").update().await?;
    waiting(p, 1, "before", Some(1), 30).await?;
    assert_eq!(queue_due().await?, 0);
    waiting(p, 2, "after", Some(2), 16).await?;
    assert_eq!(queue_due().await?, 1);
    let named: Option<i64> = db::query!("SELECT build_id FROM review_reminders").scalar().await?;
    let after: Option<i64> = db::query!("SELECT id FROM builds WHERE number = 2").scalar().await?;
    assert_eq!(named, after);

    // A database migrated before the launch still waits for it: a build an hour before it gets none
    let pid = p.id;
    db::query!("UPDATE builds SET review_state = 'approved' WHERE project_id = {pid}").update().await?;
    db::query!("UPDATE review_reminders_started SET started_at = '2000-01-01T00:00:00Z'").update().await?;
    let before = waiting(p, 3, "before-launch", Some(3), 30).await?;
    let launch = review_reminders::SINCE;
    db::query!("UPDATE builds SET completed_at = {launch}::timestamptz - interval '1 hour' WHERE id = {before}")
        .update()
        .await?;
    assert_eq!(queue_due().await?, 0);
    Ok(())
}

/// `VISUALCI_REVIEW_REMINDERS_SINCE` wins over the database's launch time: a build before it gets none.
#[laravel::test(app = cut_off)]
async fn no_reminder_for_a_build_that_finished_before_the_setting(_app: Application) -> laravel::Result<()> {
    let t = team().await?;
    db::query!("UPDATE review_reminders_started SET started_at = '2000-01-01T00:00:00Z'").update().await?;
    waiting(&t.project, 1, "feat", Some(1), 30).await?;
    assert_eq!(queue_due().await?, 0);
    assert_eq!(emailed().await?.len(), 0);
    Ok(())
}
