//! The hourly GitLab sync (sc-11969): access lost or gained in GitLab reaches people's roles within the hour, a project
//! whose bot or linker lost access is unlinked, nothing changes when GitLab fails for a project, a merge whose webhook
//! was missed still dispatches its event, and a deleted branch's waiting builds are closed. A passing GitLab failure
//! alerts only when the next run fails too.

use app::forge::events::{BranchClosed, PullRequestMerged};
use app::forge::gitlab_sync::{merged_event, sync};
use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;

const BASE: &str = "https://gitlab.com";
const MEMBERS: &str = "gitlab.com/api/v4/projects/9/members/all*";
const MERGED: &str = "gitlab.com/api/v4/projects/9/merge_requests*";
/// The project itself: its visibility, which the VisualCI project follows (sc-12351).
const PROJECT: &str = "gitlab.com/api/v4/projects/9";

/// acme/web linked through the bot by Ada (GitLab user 2002). Bob (2003) has a role through GitLab, Carol (2004) has
/// signed in with GitLab but has none. Returns the project's ID.
async fn acme() -> laravel::Result<i64> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), 'acme', 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let mut users = Vec::new();
    for (name, gitlab_id) in [("ada", "2002"), ("bob", "2003"), ("carol", "2004")] {
        let email = format!("{name}@example.com");
        let id: i64 = db::query!(
            "INSERT INTO users (pid, name, email, email_verified_at, created_at, updated_at) \
             VALUES (gen_random_uuid(), {name}, {email}, now(), now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        db::query!(
            "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
             VALUES ({id}, 'gitlab', '', {gitlab_id}, {name}, now(), now())"
        )
        .insert()
        .await?;
        users.push(id);
    }
    let (ada, bob) = (users[0], users[1]);
    for (user, role) in [(ada, "admin"), (bob, "member")] {
        db::query!(
            "INSERT INTO memberships (organization_id, user_id, role, source, synced_at, created_at, updated_at) \
             VALUES ({org}, {user}, {role}, 'gitlab', now(), now(), now())"
        )
        .insert()
        .await?;
    }
    let project: i64 = db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, linked_by, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'gitlab', 'https://gitlab.com/acme/web', '9', 'bot', {ada}, \
           now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    Ok(project)
}

/// Each person's role in acme, by name.
async fn roles() -> laravel::Result<Vec<(String, String)>> {
    let rows = db::query!("SELECT u.name, m.role FROM memberships m JOIN users u ON u.id = m.user_id ORDER BY u.name")
        .select()
        .await?;
    rows.iter().map(|r| Ok((r.try_get("name")?, r.try_get("role")?))).collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect()
}

/// GitLab as the bot (user 1001) sees acme/web: these members, and no merges.
fn gitlab(members: serde_json::Value) -> client::HttpFake {
    client::fake()
        .with("gitlab.com/api/v4/user", json!({ "id": 1001, "username": "visualci" }))
        .with(MEMBERS, members)
        .with(MERGED, json!([]))
        .with(PROJECT, json!({ "id": 9, "visibility": "private" }))
        .prevent_stray_requests()
}

fn member(id: i64, level: i64) -> serde_json::Value {
    json!({ "id": id, "access_level": level })
}

/// A project is public exactly when GitLab says its project is (sc-12351): the hourly run makes it follow, both ways.
/// An internal project, visible only to the instance's users, counts as private.
#[laravel::test]
async fn the_project_follows_gitlabs_visibility(app: Application) -> laravel::Result<()> {
    // One clock second for every run: the made-private email is keyed by the second, so a slow run (CI's coverage
    // build) would otherwise send one per transition
    app.travel_to("2027-03-05T09:00:00Z".parse::<laravel::time::Timestamp>().expect("a time"));
    let project = acme().await?;
    let public = || async { db::query!("SELECT public FROM projects WHERE id = {project}").scalar::<bool>().await };
    for (visibility, expected) in [("public", true), ("internal", false), ("public", true), ("private", false)] {
        let _gitlab = client::fake()
            .with("gitlab.com/api/v4/user", json!({ "id": 1001, "username": "visualci" }))
            .with(MEMBERS, json!([member(1001, 30), member(2002, 50)]))
            .with(MERGED, json!([]))
            .with(PROJECT, json!({ "id": 9, "visibility": visibility }))
            .prevent_stray_requests();
        sync(BASE, "bot-token").await?;
        assert_eq!(public().await?, Some(expected), "{visibility}");
    }
    let emails: Option<i64> = db::query!("SELECT count(*) FROM emails WHERE kind = 'made_private'").scalar().await?;
    // One email per project a second (its key): both changes here came within one
    assert_eq!(emails, Some(1), "its admins hear when it goes private");
    Ok(())
}

#[laravel::test]
async fn access_follows_gitlabs_members(_app: Application) -> laravel::Result<()> {
    let project = acme().await?;
    let _gitlab = gitlab(json!([member(1001, 30), member(2002, 50), member(2004, 20)]));
    let synced = sync(BASE, "bot-token").await?;
    assert_eq!((synced.people, synced.unlinked), (3, 0), "{synced:?}");
    // Bob left the project: his role through GitLab goes; Carol, a Reporter, can now read
    assert_eq!(roles().await?, pairs(&[("ada", "admin"), ("carol", "read")]));
    let checked: Option<bool> =
        db::query!("SELECT gitlab_merges_checked_at IS NOT NULL FROM projects WHERE id = {project}").scalar().await?;
    assert_eq!(checked, Some(true));
    Ok(())
}

#[laravel::test]
async fn a_project_whose_linker_or_bot_lost_access_is_unlinked(_app: Application) -> laravel::Result<()> {
    let project = acme().await?;
    // Ada is a Developer now: she can't maintain the link, and nobody gets a role through an unlinked project
    let _gitlab = gitlab(json!([member(1001, 30), member(2002, 30), member(2003, 30)]));
    assert_eq!(sync(BASE, "bot-token").await?.unlinked, 1);
    let installation: Option<Option<String>> =
        db::query!("SELECT forge_installation FROM projects WHERE id = {project}").scalar().await?;
    assert_eq!(installation, Some(None));
    assert_eq!(roles().await?, Vec::new());
    let (lost, waits) = lost(project).await?;
    assert_eq!(
        lost.as_deref(),
        Some("ada doesn't maintain acme/web any more. Someone who does can relink it in Settings.")
    );
    assert_eq!(waits, None, "the bot still reaches it");
    Ok(())
}

/// What the project page says about the lost link, and the GitLab project it waits on the bot for.
async fn lost(project: i64) -> laravel::Result<(Option<String>, Option<String>)> {
    let row =
        db::query!("SELECT link_lost, gitlab_pending_url FROM projects WHERE id = {project}").select_one().await?;
    let row = row.expect("the project");
    Ok((row.try_get("link_lost")?, row.try_get("gitlab_pending_url")?))
}

#[laravel::test]
async fn the_bot_removed_unlinks_the_project(_app: Application) -> laravel::Result<()> {
    let project = acme().await?;
    let _gitlab = client::fake()
        .with("gitlab.com/api/v4/user", json!({ "id": 1001 }))
        .with(MEMBERS, client::response().status(404).json(json!({ "message": "404 Project Not Found" })))
        .prevent_stray_requests();
    assert_eq!(sync(BASE, "bot-token").await?.unlinked, 1);
    let linked_by: Option<Option<i64>> =
        db::query!("SELECT linked_by FROM projects WHERE id = {project}").scalar().await?;
    assert_eq!(linked_by, Some(None));
    // The page says so with the fix, and waits for the bot: "Check again" links it once the bot is back
    let (lost, waits) = lost(project).await?;
    assert_eq!(
        lost.as_deref(),
        Some("VisualCI's bot can't reach acme/web any more. Invite @visualci to it as a Developer.")
    );
    assert_eq!(waits.as_deref(), Some("https://gitlab.com/acme/web"));
    Ok(())
}

#[laravel::test]
async fn nothing_changes_when_gitlab_fails_for_a_project(_app: Application) -> laravel::Result<()> {
    acme().await?;
    let _gitlab = client::fake()
        .with("gitlab.com/api/v4/user", json!({ "id": 1001 }))
        .with(MEMBERS, client::response().status(500).json(json!({ "message": "500 Internal Server Error" })))
        .prevent_stray_requests();
    let error = sync(BASE, "bot-token").await.expect_err("GitLab failed");
    assert!(error.to_string().contains("HTTP 500"), "{error}");
    assert_eq!(roles().await?, pairs(&[("ada", "admin"), ("bob", "member")]));
    Ok(())
}

#[laravel::test]
async fn a_missed_merge_is_dispatched(_app: Application) -> laravel::Result<()> {
    let project = acme().await?;
    let events = laravel::event::fake();
    let mr = |source: i64, branch: &str| {
        json!({ "iid": 4, "source_project_id": source, "target_project_id": 9, "source_branch": branch,
                "target_branch": "main", "sha": "head1", "merge_commit_sha": null, "squash_commit_sha": "squash1" })
    };
    let gitlab = client::fake()
        .with("gitlab.com/api/v4/user", json!({ "id": 1001 }))
        .with(MEMBERS, json!([member(1001, 30), member(2002, 40)]))
        .with(MERGED, json!([mr(9, "feature"), mr(12, "from-a-fork")]))
        .with(PROJECT, json!({ "id": 9, "visibility": "private" }))
        .prevent_stray_requests();
    assert_eq!(sync(BASE, "bot-token").await?.merged, 1);
    events.assert_dispatched_where::<PullRequestMerged>(|e| {
        e.project_id == project && e.head == "feature" && e.base == "main" && e.merge_commit == "squash1"
    });
    events.assert_dispatched_times::<PullRequestMerged>(1);
    // The first run asks for a day of merges; it names when, in UTC
    let asked = gitlab.sent().iter().map(|r| r.url().to_string()).find(|u| u.contains("merge_requests")).unwrap();
    assert!(asked.contains("state=merged&updated_after=20") && asked.contains("Z&"), "{asked}");
    Ok(())
}

#[test]
fn a_merged_merge_request_names_the_commit_it_merged_as() {
    let mr = |merge: Option<&str>, squash: Option<&str>, merged: Option<&str>| {
        json!({ "source_project_id": 9, "target_project_id": 9, "source_branch": "f", "target_branch": "main",
                "sha": "head", "merge_commit_sha": merge, "squash_commit_sha": squash, "merged_commit_sha": merged })
    };
    let commit = |v: serde_json::Value| merged_event(1, &v).map(|e| e.merge_commit);
    assert_eq!(commit(mr(Some("m"), Some("s"), None)).as_deref(), Some("m"));
    assert_eq!(commit(mr(None, Some("s"), None)).as_deref(), Some("s"));
    assert_eq!(commit(mr(None, None, Some("ff"))).as_deref(), Some("ff"));
    assert_eq!(commit(mr(None, None, None)).as_deref(), Some("head"));
    assert!(merged_event(1, &json!({ "source_project_id": 9, "target_project_id": 9 })).is_none());
}

#[laravel::test]
async fn a_deleted_branchs_waiting_builds_are_closed(_app: Application) -> laravel::Result<()> {
    let project = acme().await?;
    for (number, branch) in [(1, "gone"), (2, "still-here")] {
        db::query!(
            "INSERT INTO builds (pid, project_id, number, commit_sha, branch, mode, review_state, environment_info, \
               created_at, updated_at) \
             VALUES (gen_random_uuid(), {project}, {number}, 'abc', {branch}, 'ci', 'pending', '{{}}', now(), now())"
        )
        .insert()
        .await?;
    }
    let events = laravel::event::fake();
    let _gitlab = client::fake()
        .with("gitlab.com/api/v4/user", json!({ "id": 1001 }))
        .with(MEMBERS, json!([member(1001, 30), member(2002, 40)]))
        .with(MERGED, json!([]))
        .with("gitlab.com/api/v4/projects/9/repository/branches/still-here", json!({ "name": "still-here" }))
        .with("gitlab.com/api/v4/projects/9/repository/branches/*", client::response().status(404).json(json!({})))
        .with(PROJECT, json!({ "id": 9, "visibility": "private" }))
        .prevent_stray_requests();
    assert_eq!(sync(BASE, "bot-token").await?.branches_closed, 1);
    events.assert_dispatched_where::<BranchClosed>(|e| e.project_id == project && e.branch == "gone");
    events.assert_dispatched_times::<BranchClosed>(1);
    // Asked about today: not again until tomorrow
    assert_eq!(sync(BASE, "bot-token").await?.branches_closed, 0);
    Ok(())
}

/// The bot's token, `days` from today (None: it never expires), as GitLab describes it.
async fn token_expiring(days: Option<i32>) -> laravel::Result<client::HttpFake> {
    let expires: Option<String> = match days {
        Some(d) => db::query!("SELECT (current_date + {d})::text").scalar().await?,
        None => None,
    };
    Ok(client::fake()
        .with(
            "gitlab.com/api/v4/personal_access_tokens/self",
            json!({ "active": true, "revoked": false, "expires_at": expires }),
        )
        .prevent_stray_requests())
}

#[laravel::test]
async fn the_heartbeat_warns_a_month_before_the_bots_token_expires(_app: Application) -> laravel::Result<()> {
    use app::forge::gitlab_sync::bot_token_problem;
    let fake = token_expiring(Some(10)).await?;
    let problem = bot_token_problem(BASE, "bot-token").await?.expect("expires within 30 days");
    assert!(problem.contains("in 10 days") && problem.contains("Rotating the GitLab bot's token"), "{problem}");
    drop(fake);
    let fake = token_expiring(Some(60)).await?;
    assert_eq!(bot_token_problem(BASE, "bot-token").await?, None);
    drop(fake);
    let fake = token_expiring(None).await?;
    assert_eq!(bot_token_problem(BASE, "bot-token").await?, None, "a token without an expiry date");
    drop(fake);
    let _revoked = client::fake()
        .with("gitlab.com/api/v4/personal_access_tokens/self", json!({ "active": false, "revoked": true }))
        .prevent_stray_requests();
    let problem = bot_token_problem(BASE, "bot-token").await?.expect("revoked");
    assert!(problem.contains("revoked"), "{problem}");
    Ok(())
}

const GATUS: &str = "https://gatus.test/api/v1/endpoints/visualci_gitlab-sync/external";

fn heartbeat_app() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITLAB_BOT_TOKEN", "bot-token".to_string()),
            ("VISUALCI_GITLAB_SYNC_HEARTBEAT_URL", GATUS.to_string()),
            ("VISUALCI_GITLAB_SYNC_HEARTBEAT_TOKEN", "token".to_string()),
        ])
        .create()
}

/// One 502 from gitlab.com (VISUALCI-PROD-SERVER-10, 26 Dec 2026: `GET /user`, once) paged through Gatus. A 5xx is now
/// left to the next run, as a warning Sentry doesn't hear of, and the heartbeat fails when the next run fails too. A
/// refusal (401) fails it at once, and a 5xx on the token check isn't a problem with the token.
#[laravel::test(app = heartbeat_app)]
async fn a_passing_gitlab_failure_alerts_only_when_the_next_run_fails_too(_app: Application) -> laravel::Result<()> {
    use app::forge::gitlab_sync::SyncGitlab;
    let bad_gateway = || client::response().status(502).json(json!({}));
    let token = || client::response().json(json!({ "active": true, "revoked": false, "expires_at": null }));
    let fake = client::fake()
        .with("gatus.test/*", 200)
        .with(
            "gitlab.com/api/v4/user",
            client::sequence()
                .push(bad_gateway())
                .push(bad_gateway())
                .push(client::response().json(json!({ "id": 1001 })))
                .push(client::response().status(401).json(json!({ "message": "401 Unauthorized" })))
                .push(client::response().json(json!({ "id": 1001 }))),
        )
        .with(
            "gitlab.com/api/v4/personal_access_tokens/self",
            client::sequence().push(token()).push(token()).push(token()).push(token()).push(bad_gateway()),
        )
        .prevent_stray_requests();
    let pushed = |fake: &client::HttpFake| -> Vec<String> {
        let pushes = fake.sent().into_iter().filter(|r| r.url().contains("gatus.test"));
        pushes.map(|r| if r.url().contains("success=true") { "ok".into() } else { "failed".into() }).collect()
    };

    SyncGitlab.dispatch_sync().await?;
    assert!(pushed(&fake).is_empty(), "one 502 is left to the next run, and the job doesn't fail");
    SyncGitlab.dispatch_sync().await?;
    assert_eq!(pushed(&fake), ["failed"], "two in a row alert");
    SyncGitlab.dispatch_sync().await?;
    assert_eq!(pushed(&fake), ["failed", "ok"]);
    assert!(SyncGitlab.dispatch_sync().await.is_err(), "a refused token is an error");
    assert_eq!(pushed(&fake), ["failed", "ok", "failed"], "and alerts at once");
    SyncGitlab.dispatch_sync().await?;
    assert_eq!(pushed(&fake), ["failed", "ok", "failed", "ok"], "a 502 on the token check says nothing about it");
    Ok(())
}
