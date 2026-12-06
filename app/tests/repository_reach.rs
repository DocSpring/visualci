//! GitHub's answer for each linked repository is stored, so a run asks only about the repositories due and starts no
//! question after its deadline (VISUALCI-PROD-SERVER-B): the bound, not just how many calls run at once.

use std::time::{Duration, Instant};

use app::config::GithubApp;
use app::forge::reach::{Refresh, apply_reach, mark_stale, reach};
use app::models::User;
use laravel::db;
use laravel::http::client::HttpFake;
use laravel::model::create;
use laravel::testing::prelude::*;

/// A GitHub App key made once per run (base64 of its PEM).
fn app_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        use base64::Engine;
        use rsa::{Generate, pkcs1::EncodeRsaPrivateKey};
        let key = rsa::PrivateKey::generate();
        let pem = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("its PEM");
        base64::engine::general_purpose::STANDARD.encode(pem.as_bytes())
    })
}

fn github_app() -> GithubApp {
    GithubApp { app_id: Some("1".into()), private_key_base64: Some(app_key().into()), webhook_secret: None }
}

/// GitHub, where Ada (1001) maintains acme/web (42) and acme/docs (43).
fn fake_github() -> HttpFake {
    let mut fake =
        laravel::http::client::fake().with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }));
    for (id, name) in [("42", "web"), ("43", "docs")] {
        fake = fake
            .with(
                &format!("api.github.com/repositories/{id}/collaborators*"),
                json!([{ "id": 1001, "role_name": "maintain" }]),
            )
            .with(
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
    mark_stale("7", Some("42")).await?;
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
