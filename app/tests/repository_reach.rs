//! GitHub's answer for each linked repository is stored, so a run asks only about the repositories due and starts no
//! question after its deadline (VISUALCI-PROD-SERVER-B): the bound, not just how many calls run at once.

use std::time::{Duration, Instant};

use crate::github_key::app_key;
use app::config::GithubApp;
use app::forge::reach::{Refresh, apply_reach, mark_stale, reach};
use app::models::User;
use laravel::db;
use laravel::http::client::HttpFake;
use laravel::model::create;
use laravel::testing::prelude::*;

fn github_app() -> GithubApp {
    GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None }
}

/// GitHub, where Ada (1001) maintains acme/web (42) and acme/docs (43).
fn fake_github() -> HttpFake {
    github_with(&json!([{ "id": 1001, "role_name": "maintain" }]))
}

/// GitHub, where each repository's collaborators are `collaborators`.
fn github_with(collaborators: &serde_json::Value) -> HttpFake {
    let mut fake =
        laravel::http::client::fake().with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }));
    for (id, name) in [("42", "web"), ("43", "docs")] {
        fake = fake.with(&format!("api.github.com/repositories/{id}/collaborators*"), collaborators.clone()).with(
            &format!("api.github.com/repositories/{id}"),
            json!({ "id": id, "full_name": format!("acme/{name}") }),
        );
    }
    fake.prevent_stray_requests()
}

/// The repositories GitHub was asked about, by ID, in order.
fn asked(github: &HttpFake) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for r in github.sent() {
        let Some(rest) = r.url().split("/repositories/").nth(1).map(str::to_string) else { continue };
        let id = rest.split(['/', '?']).next().unwrap_or_default().to_string();
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// Acme's two projects linked through installation 7, and Ada, a member of Acme through GitHub.
async fn linked() -> laravel::Result<(i64, i64)> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    for (slug, id) in [("web", "42"), ("docs", "43")] {
        let url = format!("https://github.com/acme/{slug}");
        db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
               forge_installation, created_at, updated_at) \
             VALUES (gen_random_uuid(), {org}, {slug}, {slug}, 'github', {url}, {id}, '7', now(), now())"
        )
        .insert()
        .await?;
    }
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {ada_id}, 'member', 'github', now(), now())"
    )
    .insert()
    .await?;
    Ok((org, ada_id))
}

async fn role(org: i64, user_id: i64) -> laravel::Result<Option<String>> {
    db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {user_id}").scalar().await
}

fn later() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

#[laravel::test]
async fn a_run_past_its_deadline_asks_github_nothing_and_changes_nobody(_app: Application) -> laravel::Result<()> {
    let (org, ada) = linked().await?;
    let app = github_app();
    // Out of time before the first question: nothing is asked, and with no answer for either repository nobody's
    // access is applied (it would take Ada's away)
    let github = fake_github();
    let r = reach(&app, Instant::now(), Refresh::Due).await?;
    github.assert_nothing_sent();
    assert_eq!((r.unanswered, r.behind), (2, 2));
    assert_eq!(apply_reach(&r, &[ada]).await?, 0);
    assert_eq!(role(org, ada).await?.as_deref(), Some("member"));
    drop(github);
    // With time: both asked about, and stored
    let github = fake_github();
    let r = reach(&app, later(), Refresh::Due).await?;
    assert_eq!(asked(&github), ["42", "43"]);
    assert_eq!((r.unanswered, r.behind, r.repositories.len(), r.paths.len()), (0, 0, 2, 2));
    assert_eq!(apply_reach(&r, &[ada]).await?, 1);
    assert_eq!(role(org, ada).await?.as_deref(), Some("admin"), "maintain is admin");
    drop(github);
    // An hour hasn't passed: the next run asks nothing, and reads both from what's stored (but follows no rename
    // from a stored path, which a webhook may have overtaken)
    let github = fake_github();
    let r = reach(&app, later(), Refresh::Due).await?;
    github.assert_nothing_sent();
    assert_eq!((r.unanswered, r.behind, r.repositories.len(), r.paths.len()), (0, 0, 2, 0));
    assert_eq!(r.people["1001"].len(), 2);
    Ok(())
}

#[laravel::test]
async fn old_answers_are_asked_again_oldest_first_and_a_recheck_asks_only_stale_ones(
    _app: Application,
) -> laravel::Result<()> {
    linked().await?;
    let app = github_app();
    let github_first = fake_github();
    reach(&app, later(), Refresh::Due).await?;
    drop(github_first);
    let github_now = fake_github();
    reach(&app, later(), Refresh::Due).await?;
    github_now.assert_nothing_sent();
    drop(github_now);
    db::query!(
        "UPDATE repository_reach SET checked_at = now() - CASE repository_id WHEN '42' THEN interval '2 hours' \
           ELSE interval '3 hours' END"
    )
    .update()
    .await?;
    // A recheck a webhook queued doesn't ask about old answers, only stale ones
    let github = fake_github();
    let r = reach(&app, later(), Refresh::Stale).await?;
    github.assert_nothing_sent();
    assert_eq!((r.unanswered, r.behind, r.repositories.len()), (0, 0, 2));
    drop(github);
    mark_stale(Some("7"), Some("42")).await?;
    let github = fake_github();
    reach(&app, later(), Refresh::Stale).await?;
    assert_eq!(asked(&github), ["42"]);
    drop(github);
    // The hourly sync asks about the rest, oldest first; past its deadline, the old answers stand and it says so
    let github = fake_github();
    let r = reach(&app, Instant::now(), Refresh::Due).await?;
    github.assert_nothing_sent();
    assert_eq!((r.unanswered, r.behind, r.repositories.len()), (0, 1, 2));
    drop(github);
    db::query!("UPDATE repository_reach SET checked_at = now() - interval '2 hours' WHERE repository_id = '42'")
        .update()
        .await?;
    let github = fake_github();
    let r = reach(&app, later(), Refresh::Due).await?;
    assert_eq!(asked(&github), ["43", "42"], "the oldest answer first");
    assert_eq!(r.behind, 0);
    Ok(())
}

#[laravel::test]
async fn an_answer_for_a_link_that_went_is_dropped(_app: Application) -> laravel::Result<()> {
    linked().await?;
    let app = github_app();
    let _github = fake_github();
    reach(&app, later(), Refresh::Due).await?;
    db::query!("UPDATE projects SET forge_installation = NULL WHERE repository_id = '43'").update().await?;
    let r = reach(&app, later(), Refresh::Due).await?;
    assert_eq!(r.repositories.keys().collect::<Vec<_>>(), ["42"]);
    let kept: Vec<String> = db::query!("SELECT repository_id FROM repository_reach")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("repository_id"))
        .collect::<Result<_, _>>()?;
    assert_eq!(kept, ["42"]);
    Ok(())
}

/// A collaborator change marks its repository's answer stale; a team or organization change, every repository through
/// the installation. A recheck then asks GitHub about those before applying anyone's access.
#[laravel::test]
async fn membership_webhooks_mark_the_answers_they_may_change_stale(_app: Application) -> laravel::Result<()> {
    use app::forge::webhooks::{handle, read_event};
    linked().await?;
    let app = github_app();
    let github = fake_github();
    reach(&app, later(), Refresh::Due).await?;
    drop(github);
    let stale = || async {
        let rows = db::query!("SELECT repository_id FROM repository_reach WHERE stale_at IS NOT NULL ORDER BY 1")
            .select()
            .await?;
        rows.iter().map(|r| r.try_get::<String>("repository_id")).collect::<Result<Vec<_>, _>>()
    };
    let jobs = laravel::queue::fake();
    let member = json!({
        "action": "removed", "member": { "id": 1001 }, "installation": { "id": 7 },
        "repository": { "id": 43, "full_name": "acme/docs" },
    });
    handle(&app, read_event("member", &member).map_err(laravel::Error::msg)?, true).await?;
    assert_eq!(stale().await?, ["43"]);
    let team = json!({ "action": "removed_from_repository", "installation": { "id": 7 } });
    handle(&app, read_event("team", &team).map_err(laravel::Error::msg)?, true).await?;
    assert_eq!(stale().await?, ["42", "43"]);
    jobs.assert_pushed_times::<app::forge::webhooks::RecheckAccess>(2);
    let github = fake_github();
    let r = reach(&app, later(), Refresh::Stale).await?;
    assert_eq!(asked(&github).len(), 2);
    assert_eq!(r.behind, 0);
    assert!(stale().await?.is_empty());
    Ok(())
}

/// A webhook that removes a collaborator has their repository asked about again at once: the recheck it queues asks
/// GitHub about that repository before applying anyone's access, and its answer takes the access away. Worst case,
/// the debounce's 2 minutes.
#[laravel::test]
async fn a_removed_collaborator_loses_access_at_the_recheck_the_webhook_queues(
    _app: Application,
) -> laravel::Result<()> {
    use app::forge::webhooks::{handle, read_event};
    let (org, ada) = linked().await?;
    let app = github_app();
    let github = fake_github();
    apply_reach(&reach(&app, later(), Refresh::Due).await?, &[ada]).await?;
    assert_eq!(role(org, ada).await?.as_deref(), Some("admin"));
    drop(github);
    let _jobs = laravel::queue::fake();
    for id in [42, 43] {
        let removed = json!({
            "action": "removed", "member": { "id": 1001 }, "installation": { "id": 7 },
            "repository": { "id": id, "full_name": "acme/x" },
        });
        handle(&app, read_event("member", &removed).map_err(laravel::Error::msg)?, true).await?;
    }
    // GitHub no longer lists Ada on either: the recheck asks about both (and nothing else), and she goes
    let github = github_with(&json!([]));
    assert_eq!(app::forge::reach::recheck(&app, &[ada]).await?, (1, false));
    assert_eq!(asked(&github), ["42", "43"]);
    assert_eq!(role(org, ada).await?, None, "her GitHub membership went");
    Ok(())
}

/// A repository made private or public is asked about again at once too, and its organizations' members rechecked.
#[laravel::test]
async fn a_visibility_change_marks_the_repository_stale_and_rechecks_its_organization(
    _app: Application,
) -> laravel::Result<()> {
    use app::forge::webhooks::{RecheckAccess, handle, read_event};
    let (_, ada) = linked().await?;
    let app = github_app();
    let github = fake_github();
    reach(&app, later(), Refresh::Due).await?;
    drop(github);
    let jobs = laravel::queue::fake();
    let privatized = json!({
        "action": "privatized", "installation": { "id": 7 },
        "repository": { "id": 42, "full_name": "acme/web", "private": true },
    });
    handle(&app, read_event("repository", &privatized).map_err(laravel::Error::msg)?, true).await?;
    let stale: Vec<String> = db::query!("SELECT repository_id FROM repository_reach WHERE stale_at IS NOT NULL")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("repository_id"))
        .collect::<Result<_, _>>()?;
    assert_eq!(stale, ["42"]);
    assert!(jobs.pushed::<RecheckAccess>().iter().any(|j| j.job().user_ids == vec![ada]));
    Ok(())
}

/// An answer past the hard maximum age grants nothing, whether GitHub keeps failing for its repository or runs had no
/// time for it: access fails closed (here Ada's, through both repositories). GitHub failing for one repository
/// doesn't stop the others being asked about, and the run reports it.
#[laravel::test]
async fn an_answer_past_the_hard_maximum_age_grants_nothing(_app: Application) -> laravel::Result<()> {
    let (org, ada) = linked().await?;
    let app = github_app();
    let github = fake_github();
    apply_reach(&reach(&app, later(), Refresh::Due).await?, &[ada]).await?;
    assert_eq!(role(org, ada).await?.as_deref(), Some("admin"));
    drop(github);
    let too_old = i64::try_from(app::forge::reach::HARD_MAX_AGE.as_secs()).unwrap() + 60;
    db::query!("UPDATE repository_reach SET checked_at = now() - make_interval(secs => {too_old})").update().await?;
    // GitHub fails for both: neither answer can be renewed, and neither grants anything
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/*", laravel::http::client::response().status(502).json(json!({})))
        .prevent_stray_requests();
    let r = reach(&app, later(), Refresh::Due).await?;
    assert!(r.failed.is_some());
    assert_eq!(r.unanswered, 0);
    assert_eq!(r.expired.len(), 2);
    assert!(r.people.is_empty());
    apply_reach(&r, &[ada]).await?;
    assert_eq!(role(org, ada).await?, None, "fails closed");
    // The hourly sync does the same and reports GitHub's failure, but unlinks nothing for an answer too old
    db::query!("UPDATE projects SET linked_by = {ada}").update().await?;
    let synced = app::forge::sync::sync_github(&app).await;
    assert!(synced.is_err());
    let linked: Option<i64> =
        db::query!("SELECT count(*) FROM projects WHERE forge_installation = '7'").scalar().await?;
    assert_eq!(linked, Some(2));
    Ok(())
}

/// The hard maximum age doesn't wait for GitHub: a sync stopped by its rate limit still applies access from the stored
/// answers, without a GitHub call, so an answer past it stops granting access (and nobody is unlinked).
#[laravel::test]
async fn a_rate_limited_sync_still_drops_access_past_the_hard_maximum_age(_app: Application) -> laravel::Result<()> {
    let (org, ada) = linked().await?;
    db::query!("UPDATE projects SET linked_by = {ada}").update().await?;
    let app = github_app();
    let github = fake_github();
    apply_reach(&reach(&app, later(), Refresh::Due).await?, &[ada]).await?;
    assert_eq!(role(org, ada).await?.as_deref(), Some("admin"));
    drop(github);
    let too_old = i64::try_from(app::forge::reach::HARD_MAX_AGE.as_secs()).unwrap() + 60;
    db::query!("UPDATE repository_reach SET checked_at = now() - make_interval(secs => {too_old})").update().await?;
    // Every GitHub call is rate limited, the installation token's included
    let github = laravel::http::client::fake()
        .with(
            "api.github.com/*",
            laravel::http::client::response()
                .status(403)
                .header("x-ratelimit-remaining", "0")
                .json(json!({ "message": "API rate limit exceeded for installation" })),
        )
        .prevent_stray_requests();
    let synced = app::forge::sync::sync_github(&app).await?;
    assert!(synced.deferred, "{synced:?}");
    assert_eq!(synced.changed, 1);
    assert_eq!(role(org, ada).await?, None, "fails closed with GitHub rate limited");
    let linked: Option<i64> =
        db::query!("SELECT count(*) FROM projects WHERE forge_installation = '7'").scalar().await?;
    assert_eq!(linked, Some(2), "a rate limit unlinks nobody");
    // And applying from what's stored asks GitHub nothing
    let sent = github.sent().len();
    let r = app::forge::reach::stored_reach().await?;
    assert_eq!(github.sent().len(), sent);
    assert_eq!(r.expired.len(), 2);
    Ok(())
}

/// GitHub, where every repository answers with `fake` (a status, a failed connection).
fn github_failing(fake: impl Into<laravel::http::client::FakeHandler>) -> HttpFake {
    laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/*", fake)
        .prevent_stray_requests()
}

/// Ages both stored answers to `secs` seconds.
async fn age_answers(secs: i64) -> laravel::Result<()> {
    db::query!("UPDATE repository_reach SET checked_at = now() - make_interval(secs => {secs})").update().await?;
    Ok(())
}

/// One 502 from GitHub (VISUALCI-PROD-SERVER-Y, 21 Dec 2026) is asked again within the run, and the answer it then
/// gives is stored as any other.
#[laravel::test]
async fn a_moments_failure_is_asked_again_in_the_run(_app: Application) -> laravel::Result<()> {
    let (_, ada) = linked().await?;
    let app = github_app();
    let github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with(
            "api.github.com/repositories/42",
            laravel::http::client::sequence()
                .push(laravel::http::client::response().status(502).json(json!({})))
                .push(json!({ "id": 42, "full_name": "acme/web" })),
        )
        .with("api.github.com/repositories/43", json!({ "id": 43, "full_name": "acme/docs" }))
        .with("api.github.com/repositories/*/collaborators*", json!([{ "id": 1001, "role_name": "maintain" }]))
        .prevent_stray_requests();
    let r = reach(&app, later(), Refresh::Due).await?;
    assert!(r.failed.is_none(), "{:?}", r.failed);
    assert_eq!((r.unanswered, r.behind), (0, 0));
    assert_eq!(github.sent().iter().filter(|q| q.url().ends_with("/repositories/42")).count(), 2);
    assert_eq!(r.repositories.len(), 2);
    apply_reach(&r, &[ada]).await?;
    Ok(())
}

/// GitHub failing for a moment (a 5xx, or no answer at all) on an answer younger than REPORT_AGE is a warning: the
/// stored answer stands, and the hourly sync and its heartbeat stay healthy. Once the answer is REPORT_AGE old (GitHub
/// failed on runs in a row), it's reported. Any other failure is reported straight away.
#[laravel::test]
async fn a_transient_failure_is_reported_only_when_it_goes_on(_app: Application) -> laravel::Result<()> {
    let (org, ada) = linked().await?;
    let app = github_app();
    let github = fake_github();
    apply_reach(&reach(&app, later(), Refresh::Due).await?, &[ada]).await?;
    drop(github);
    let hour = i64::try_from(app::forge::reach::MAX_AGE.as_secs()).unwrap();
    let report_age = i64::try_from(app::forge::reach::REPORT_AGE.as_secs()).unwrap();
    for quiet in [
        laravel::http::client::FakeHandler::from(laravel::http::client::response().status(502).json(json!({}))),
        laravel::http::client::failed_connection(),
    ] {
        age_answers(hour + 60).await?;
        let github = github_failing(quiet);
        let r = reach(&app, later(), Refresh::Due).await?;
        assert!(r.failed.is_none(), "{:?}", r.failed);
        assert_eq!((r.behind, r.expired.len(), r.repositories.len()), (0, 0, 2));
        assert_eq!(github.sent().iter().filter(|q| q.url().ends_with("/repositories/42")).count(), 2, "asked again");
        app::forge::sync::sync_github(&app).await?;
        assert_eq!(role(org, ada).await?.as_deref(), Some("admin"), "the stored answer stands");
        drop(github);
    }
    // Still failing once the answer is REPORT_AGE old: reported, and the sync fails
    age_answers(report_age + 60).await?;
    let github = github_failing(laravel::http::client::response().status(502).json(json!({})));
    assert!(reach(&app, later(), Refresh::Due).await?.failed.is_some());
    assert!(app::forge::sync::sync_github(&app).await.is_err());
    drop(github);
    // A refusal that isn't a rate limit is reported however young the answer
    age_answers(hour + 60).await?;
    let _github = github_failing(laravel::http::client::response().status(403).json(json!({ "message": "Forbidden" })));
    assert!(reach(&app, later(), Refresh::Due).await?.failed.is_some());
    Ok(())
}
