//! Codeberg and Forgejo as a forge (sc-8518): signing in stores the person's refresh token sealed, linking needs the
//! bot as a writer and the person as an admin (read with their own token), the hourly recheck follows each person's
//! repositories and removes what a revoked sign-in gave, the sync follows renames and missed merges, and statuses and
//! comments go to Forgejo's API.

use app::forge::forgejo_sync::{merged_event, sync};

use super::*;

#[test]
fn codeberg_urls_are_forgejo_repositories() {
    let r = Repository::parse("https://codeberg.org/acme/web.git").expect("a repository");
    assert_eq!(
        (r.forge, r.path.as_str(), r.url.as_str()),
        (ForgeKind::Forgejo, "acme/web", "https://codeberg.org/acme/web")
    );
    assert!(Repository::parse("https://codeberg.org/acme").is_none(), "an owner, not a repository");
    assert!(Repository::parse("https://codeberg.org/acme/web/pulls/3").is_none(), "a page of it");
    let own = Repository::parse_forgejo("https://git.example.com/acme/web").expect("any Forgejo");
    assert_eq!((own.forge, own.site_url()), (ForgeKind::Forgejo, "https://git.example.com"));
    assert!(Repository::parse_forgejo("https://git.example.com/acme/../web").is_none());
}

/// Ada (Codeberg user 2002), admin of `acme`; `web`, not linked yet. Her identity holds a refresh token when `token`.
async fn ada(token: bool) -> laravel::Result<(User, Project)> {
    let ada = person("Ada", "ada@example.com").await?;
    let web = acme_web(&ada).await?;
    codeberg_identity(ada.id, "2002", "ada").await?;
    if token {
        remember_ada(ada.id).await?;
    }
    Ok((ada, web))
}

/// Ada's refresh token, as signing in with Codeberg stores it.
async fn remember_ada(user_id: i64) -> laravel::Result<()> {
    let identity = app::forge::Identity {
        forge: ForgeKind::Forgejo,
        id: "2002".into(),
        login: "ada".into(),
        name: None,
        avatar_url: None,
        verified_emails: Vec::new(),
        site: String::new(),
    };
    app::forge::forgejo_access::remember(user_id, &identity, Some("refresh-1"), None).await
}

/// Codeberg's token endpoint, trading any refresh token for `access` and a new refresh token.
fn token_endpoint(access: &str) -> serde_json::Value {
    json!({ "access_token": access, "refresh_token": "refresh-2", "token_type": "bearer", "expires_in": 3600 })
}

fn repo(id: i64, admin: bool, push: bool) -> serde_json::Value {
    json!({
        "id": id, "full_name": "acme/web", "html_url": "https://codeberg.org/acme/web", "private": false,
        "default_branch": "main", "permissions": { "admin": admin, "push": push, "pull": true },
    })
}

/// Linking asks the bot whether it can write, and Ada's own token (from her stored refresh token) whether she's an
/// admin; the new refresh token Codeberg issued replaces the old one.
#[laravel::test(app = forgejo)]
async fn an_admin_links_a_codeberg_repository_the_bot_writes_to(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada(true).await?;
    let fake = client::fake()
        .with("codeberg.org/login/oauth/access_token", token_endpoint("ada-access"))
        .with("codeberg.org/api/v1/repos/acme/web", repo(9, true, true))
        .prevent_stray_requests();
    let linked = app::forge::link::link_repository(web, &ada, "https://codeberg.org/acme/web", None, false).await?;
    assert_eq!(linked.forge.as_deref(), Some("forgejo"));
    assert_eq!((linked.repository_id.as_deref(), linked.forge_installation.as_deref()), (Some("9"), Some("bot")));
    let asked_as: Vec<String> = fake
        .sent()
        .iter()
        .filter(|r| r.url().ends_with("/repos/acme/web"))
        .map(|r| r.header("authorization").unwrap_or_default().to_string())
        .collect();
    assert!(asked_as.iter().any(|a| a.ends_with("bot-token")) && asked_as.iter().any(|a| a.ends_with("ada-access")));
    let refresh = fake.sent().into_iter().find(|r| r.url().ends_with("/access_token")).expect("a refresh");
    let form = String::from_utf8_lossy(refresh.body()).to_string();
    assert!(form.contains("refresh_token=refresh-1") && form.contains("client_id=sign-in-id"), "{form}");
    let sealed: Option<String> =
        db::query!("SELECT refresh_token_enc FROM identities WHERE forge = 'forgejo'").scalar().await?.flatten();
    let stored = laravel::crypt::decrypt_string(&sealed.unwrap_or_default()).unwrap_or_default();
    assert!(stored.contains("refresh-2"), "the new refresh token is stored");
    Ok(())
}

#[laravel::test(app = forgejo)]
async fn linking_needs_a_writing_bot_an_admin_and_a_sign_in(_app: Application) -> laravel::Result<()> {
    let url = "https://codeberg.org/acme/web";
    let (ada, web) = ada(false).await?;
    let error = |e: laravel::Error| e.to_string();
    {
        let _fake = client::fake().with("codeberg.org/api/v1/repos/acme/web", repo(9, false, false));
        let refused = app::forge::link::link_repository(web.clone(), &ada, url, None, false).await.map_err(error);
        let refused = refused.expect_err("the bot can only read");
        assert!(
            refused.contains(
                "VisualCI can't reach acme/web yet. Add visualci as a collaborator with Write access, then try again."
            ),
            "{refused}"
        );
    }
    {
        let _fake = client::fake().with("codeberg.org/api/v1/repos/acme/web", repo(9, false, true));
        let refused = app::forge::link::link_repository(web.clone(), &ada, url, None, false).await.map_err(error);
        let refused = refused.expect_err("no refresh token stored");
        assert!(refused.contains("sign in with Codeberg again"), "{refused}");
    }
    remember_ada(ada.id).await?;
    let _fake = client::fake()
        .with("codeberg.org/login/oauth/access_token", token_endpoint("ada-access"))
        .with("codeberg.org/api/v1/repos/acme/web", repo(9, false, true));
    let refused = app::forge::link::link_repository(web, &ada, url, None, false).await.map_err(error);
    assert!(refused.expect_err("a writer, not an admin").contains("only an admin or maintainer"));
    Ok(())
}

/// The hourly sync queues each person's recheck rather than running it: Codeberg takes about 8 s to list someone's
/// repositories (11 Dec 2026), so rechecking everyone inline would outgrow the sync's minute. They go on the low queue,
/// spread over the hour so Codeberg never gets a burst, and someone whose recheck hasn't run yet isn't queued again
/// until it's two hours old.
#[laravel::test(app = forgejo)]
async fn the_sync_queues_each_person_s_recheck_spread_over_the_hour(_app: Application) -> laravel::Result<()> {
    use app::forge::forgejo_access::{LOW_QUEUE, RecheckForgejoAccess, SPREAD_SECONDS};
    let jobs = laravel::queue::fake();
    let (ada, _) = ada(true).await?;
    let grace = person("Grace", "grace@example.com").await?;
    let (ada_id, grace_id) = (ada.id, grace.id);
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, refresh_token_enc, created_at, updated_at) \
         SELECT {grace_id}, 'forgejo', '', '2003', 'grace', refresh_token_enc, now(), now() FROM identities \
         WHERE user_id = {ada_id}"
    )
    .insert()
    .await?;
    let _codeberg = client::fake().prevent_stray_requests();
    assert_eq!(app::forge::forgejo_sync::sync(None).await?.rechecks, 2);
    let pushed = jobs.pushed::<RecheckForgejoAccess>();
    let delays: Vec<u64> = pushed.iter().map(|p| p.delay().as_secs()).collect();
    assert_eq!(delays, [0, u64::try_from(SPREAD_SECONDS / 2).unwrap_or(0)]);
    assert!(pushed.iter().all(|p| p.queue() == LOW_QUEUE), "on the low queue");

    // Still waiting: not queued again; lost (queued over two hours ago): queued again
    assert_eq!(app::forge::forgejo_sync::sync(None).await?.rechecks, 0);
    db::query!(
        "UPDATE identities SET access_recheck_queued_at = now() - interval '3 hours' WHERE user_id = {grace_id}"
    )
    .update()
    .await?;
    assert_eq!(app::forge::forgejo_sync::sync(None).await?.rechecks, 1);
    jobs.assert_pushed_times::<RecheckForgejoAccess>(3);
    Ok(())
}

/// The hourly recheck: Ada's memberships follow the repositories Codeberg lists for her, with her own token; a
/// refresh Codeberg refuses (she revoked VisualCI there) removes what Codeberg gave her and forgets the token.
#[laravel::test(app = forgejo)]
async fn the_recheck_follows_each_person_s_own_repositories(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada(true).await?;
    let user_id = ada.id;
    link_to_codeberg(web.id).await?;
    db::query!("UPDATE memberships SET source = 'forgejo', role = 'read' WHERE user_id = {user_id}").update().await?;
    let role =
        || async move { db::query!("SELECT role FROM memberships WHERE user_id = {user_id}").scalar::<String>().await };
    {
        let _fake = client::fake()
            .with("codeberg.org/login/oauth/access_token", token_endpoint("ada-access"))
            .with("codeberg.org/api/v1/user/repos*", json!([repo(9, false, true)]))
            .prevent_stray_requests();
        assert_eq!(app::forge::forgejo_access::recheck_all().await?, 1);
    }
    assert_eq!(role().await?.as_deref(), Some("member"), "push is a member");
    {
        let _fake = client::fake()
            .with(
                "codeberg.org/login/oauth/access_token",
                client::response().status(400).json(json!({ "error": "invalid_grant" })),
            )
            .prevent_stray_requests();
        assert_eq!(app::forge::forgejo_access::recheck_all().await?, 1);
    }
    assert_eq!(role().await?, None, "a revoked sign-in gives nothing");
    let failed: Option<bool> =
        db::query!("SELECT refresh_token_enc IS NULL AND refresh_failed_at IS NOT NULL FROM identities")
            .scalar()
            .await?;
    assert_eq!(failed, Some(true));
    Ok(())
}

async fn linked_web() -> laravel::Result<i64> {
    let (_, web) = ada(false).await?;
    Ok(link_to_codeberg(web.id).await?.id)
}

/// The sync reads the repository by its ID: a rename is followed, its visibility too, and a merge whose delivery was
/// missed is dispatched (a fork's isn't).
#[laravel::test(app = forgejo)]
async fn the_sync_follows_renames_visibility_and_missed_merges(_app: Application) -> laravel::Result<()> {
    let id = linked_web().await?;
    let events = laravel::event::fake();
    let mut moved = repo(9, false, true);
    moved["html_url"] = json!("https://codeberg.org/acme/site");
    moved["private"] = json!(true);
    let pr = |head_repo: i64, branch: &str| {
        json!({ "number": 3, "merged": true, "merge_commit_sha": "m1", "updated_at": "2099-01-01T00:00:00Z",
                "head": { "ref": branch, "sha": "h1", "repo": { "id": head_repo } }, "base": { "ref": "main", "repo": { "id": 9 } } })
    };
    let _fake = client::fake()
        .with("codeberg.org/api/v1/repositories/9", moved)
        .with("codeberg.org/api/v1/repos/acme/web/pulls*", json!([pr(9, "feature"), pr(12, "from-a-fork")]))
        .prevent_stray_requests();
    let synced = sync(Some(("https://codeberg.org", "bot-token"))).await?;
    assert_eq!((synced.renamed, synced.merged, synced.unlinked), (1, 1, 0), "{synced:?}");
    events.assert_dispatched_times::<app::forge::events::PullRequestMerged>(1);
    let row = db::query!("SELECT repository_url, public FROM projects WHERE id = {id}").select_one().await?.unwrap();
    assert_eq!(row.try_get::<String>("repository_url")?, "https://codeberg.org/acme/site");
    assert!(!row.try_get::<bool>("public")?);
    Ok(())
}

#[laravel::test(app = forgejo)]
async fn a_repository_the_bot_cant_write_to_is_unlinked(_app: Application) -> laravel::Result<()> {
    let id = linked_web().await?;
    let _fake =
        client::fake().with("codeberg.org/api/v1/repositories/9", repo(9, false, false)).prevent_stray_requests();
    assert_eq!(sync(Some(("https://codeberg.org", "bot-token"))).await?.unlinked, 1);
    let installation: Option<Option<String>> =
        db::query!("SELECT forge_installation FROM projects WHERE id = {id}").scalar().await?;
    assert_eq!(installation, Some(None));
    let lost: Option<Option<String>> = db::query!("SELECT link_lost FROM projects WHERE id = {id}").scalar().await?;
    assert_eq!(
        lost.flatten().as_deref(),
        Some(
            "VisualCI's bot can't write to acme/web any more. Add @visualci to it as a collaborator with Write access, \
             then relink it in Settings."
        )
    );
    let project = app::models::Project::find(id).await?.expect("the project");
    let fix = app::forge::link_lost::fix(&project).await?.expect("a link to the fix");
    assert_eq!(fix.url, "https://codeberg.org/acme/web/settings/collaboration");
    assert_eq!(fix.label, "Add @visualci on Codeberg");
    Ok(())
}

#[test]
fn a_merged_pull_request_names_its_merge_commit() {
    let pr = json!({ "merged": true, "merge_commit_sha": null, "head": { "ref": "f", "sha": "h", "repo": { "id": 9 } },
                     "base": { "ref": "main", "repo": { "id": 9 } } });
    let event = merged_event(1, &pr).expect("merged");
    assert_eq!((event.merge_commit.as_str(), event.head.as_str()), ("h", "f"), "a fast-forward's is its last commit");
    assert!(merged_event(1, &json!({ "merged": false })).is_none());
}

/// A build's check is a commit status on Forgejo, and its pull request comment an issue comment, edited in place.
#[laravel::test(app = forgejo)]
async fn checks_and_comments_go_to_forgejo(_app: Application) -> laravel::Result<()> {
    use app::forge::report::{Check, report_check, target, upsert_comment};
    let id = linked_web().await?;
    let project = Project::find_or_fail(id).await?;
    let (target, repository) = target(&project).await?.expect("a target");
    let fake = client::fake()
        .with("codeberg.org/api/v1/repos/acme/web/statuses/abc", json!({ "id": 1 }))
        .with("codeberg.org/api/v1/repos/acme/web/issues/4/comments", json!([]))
        .with("codeberg.org/api/v1/repos/acme/web/issues/comments/77", json!({ "id": 77 }))
        .prevent_stray_requests();
    let check = Check {
        name: "VisualCI".into(),
        head_sha: "abc".into(),
        status: "completed".into(),
        conclusion: Some("failure".into()),
        details_url: "https://app.visualci.com/acme/web/builds/1".into(),
        title: "2 changes to review".into(),
        summary: String::new(),
    };
    assert_eq!(report_check(&target, &repository, None, &[], &check).await?, "VisualCI");
    let status = fake.sent().into_iter().find(|r| r.url().ends_with("/statuses/abc")).expect("a status");
    let body: serde_json::Value = status.json()?;
    assert_eq!((body["state"].as_str(), body["context"].as_str()), (Some("failure"), Some("VisualCI")));
    assert_eq!(upsert_comment(&target, &repository, 4, Some("77"), "body").await?, "77");
    assert!(fake.sent().iter().any(|r| r.method() == "PATCH" && r.url().ends_with("/issues/comments/77")));
    Ok(())
}
