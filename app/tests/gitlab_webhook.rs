//! A GitLab project's webhook (sc-11967): deliveries checked against the project's own secret and read into the
//! domain's forge events, the secret shown only to admins, and VisualCI's bot adding the hook when it's a Maintainer.

use app::forge::gitlab_webhook::{GitlabEvent, read_event, same_secret};
use app::models::{Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

fn gitlab() -> Application {
    app::testing::configure().with_env("VISUALCI_GITLAB_BOT_TOKEN", "bot-token").create()
}

/// Ada, admin of `acme`, and Bob, a member; `web` linked to gitlab.com/acme/web through the bot.
async fn linked() -> laravel::Result<(User, User, Project)> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let bob = create!(User { pid: laravel::str::uuid7(), name: "Bob", email: "bob@example.com", staff: false }).await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    fixtures::member(&org, &bob, "member").await?;
    let web = fixtures::project(&org, "web").await?;
    let id = web.id;
    db::query!(
        "UPDATE projects SET forge = 'gitlab', forge_installation = 'bot', repository_id = '9', \
           repository_url = 'https://gitlab.com/acme/web' WHERE id = {id}"
    )
    .update()
    .await?;
    Ok((ada, bob, Project::find_or_fail(id).await?))
}

fn mr(action: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut attributes = json!({
        "action": action, "source_branch": "feature", "target_branch": "main", "source_project_id": 9,
        "target_project_id": 9, "merge_commit_sha": "m1", "last_commit": { "id": "h1" }, "iid": 7,
    });
    if let (Some(a), Some(e)) = (attributes.as_object_mut(), extra.as_object()) {
        a.extend(e.clone());
    }
    json!({ "object_kind": "merge_request", "project": { "id": 9 }, "object_attributes": attributes })
}

#[test]
fn deliveries_read_as_forge_events() {
    let merged = |head_sha: Option<&str>, commit: &str| GitlabEvent::Merged {
        head: "feature".into(),
        base: "main".into(),
        merge_commit: commit.into(),
        head_sha: head_sha.map(str::to_string),
    };
    assert_eq!(read_event("Merge Request Hook", &mr("merge", json!({}))), merged(Some("h1"), "m1"));
    // A squash merge with no merge commit: the squash commit is what the target branch has
    let squashed = mr("merge", json!({ "merge_commit_sha": null, "squash_commit_sha": "s1" }));
    assert_eq!(read_event("Merge Request Hook", &squashed), merged(Some("h1"), "s1"));
    assert_eq!(
        read_event("Merge Request Hook", &mr("close", json!({}))),
        GitlabEvent::Closed { branch: "feature".into(), why: "pull_request" }
    );
    assert_eq!(
        read_event("Merge Request Hook", &mr("reopen", json!({}))),
        GitlabEvent::Reopened { branch: "feature".into() }
    );
    // A fork's merge request, an update, a merge without its commit: nothing to do
    for ignored in [
        mr("merge", json!({ "source_project_id": 10 })),
        mr("update", json!({})),
        mr("merge", json!({ "merge_commit_sha": null, "squash_commit_sha": null, "last_commit": null })),
    ] {
        assert!(matches!(read_event("Merge Request Hook", &ignored), GitlabEvent::Ignored(_)), "{ignored}");
    }
    // Fast-forwarded (review of #683, F01): no merge or squash commit, so the API is asked
    assert_eq!(
        read_event("Merge Request Hook", &mr("merge", json!({ "merge_commit_sha": null, "squash_commit_sha": null }))),
        GitlabEvent::FastForwarded { head: "feature".into(), base: "main".into(), head_sha: "h1".into(), iid: 7 }
    );
    let zeros = "0".repeat(40);
    assert_eq!(
        read_event("Push Hook", &json!({ "ref": "refs/heads/feature", "after": zeros })),
        GitlabEvent::Closed { branch: "feature".into(), why: "branch_deleted" }
    );
    assert!(matches!(
        read_event("Push Hook", &json!({ "ref": "refs/heads/feature", "after": "abc" })),
        GitlabEvent::Ignored(_)
    ));
    assert!(matches!(
        read_event("Push Hook", &json!({ "ref": "refs/tags/v1", "after": zeros })),
        GitlabEvent::Ignored(_)
    ));
    assert!(matches!(read_event("Note Hook", &json!({})), GitlabEvent::Ignored(_)));
    assert!(same_secret("abc", "abc") && !same_secret("abc", "abX") && !same_secret("abc", ""));
}

async fn deliver(
    app: &Application,
    project: &Project,
    token: &str,
    kind: &str,
    body: &serde_json::Value,
) -> TestResponse {
    deliver_from(app, GITLAB, project, token, kind, body).await
}

/// One of gitlab.com's webhook addresses (`VISUALCI_GITLAB_HOOK_ADDRESSES`'s default).
const GITLAB: [u8; 4] = [34, 74, 226, 1];

async fn deliver_from(
    app: &Application,
    ip: [u8; 4],
    project: &Project,
    token: &str,
    kind: &str,
    body: &serde_json::Value,
) -> TestResponse {
    app.post(format!("/webhooks/gitlab/{}", project.pid))
        .with_ip(ip)
        .header("x-gitlab-event", kind)
        .header("x-gitlab-token", token)
        .header("content-type", "application/json")
        .body(body.to_string())
        .await
}

#[laravel::test(app = gitlab)]
async fn a_merged_merge_request_carries_its_approvals_once_its_secret_matches(app: Application) -> laravel::Result<()> {
    let (_, _, web) = linked().await?;
    let merged = mr("merge", json!({}));
    // No secret yet (nobody has seen the setup): refused, as for an unknown project
    deliver(&app, &web, "anything", "Merge Request Hook", &merged).await.assert_status(401);
    let secret = app::forge::gitlab_webhook::secret(&web).await?;
    assert_eq!(app::forge::gitlab_webhook::secret(&web).await?, secret, "made once");
    deliver(&app, &web, "wrong", "Merge Request Hook", &merged).await.assert_status(401);
    let id = web.id;
    let seen: Option<bool> =
        db::query!("SELECT forge_webhook_at IS NOT NULL FROM projects WHERE id = {id}").scalar().await?;
    assert_eq!(seen, Some(false), "a refused delivery doesn't count");

    deliver(&app, &web, &secret, "Merge Request Hook", &merged)
        .await
        .assert_ok()
        .assert_json_path("dispatched", "merged");
    // Twice is the same as once
    deliver(&app, &web, &secret, "Merge Request Hook", &merged).await.assert_ok();
    let merges: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM merges WHERE project_id = {id} AND head_branch = 'feature' AND base_branch = 'main' \
           AND merge_commit = 'm1'"
    )
    .scalar()
    .await?;
    assert_eq!(merges, Some(1));
    let seen: Option<bool> =
        db::query!("SELECT forge_webhook_at IS NOT NULL FROM projects WHERE id = {id}").scalar().await?;
    assert_eq!(seen, Some(true), "the settings page says it works");
    // GitLab's Test button (a push) is verified and ignored
    let test = json!({ "ref": "refs/heads/main", "after": "abc", "project": { "id": 9 } });
    deliver(&app, &web, &secret, "Push Hook", &test).await.assert_ok().assert_json_path("ignored", "a push");

    // Linked to GitHub instead: refused like an unknown project
    db::query!("UPDATE projects SET forge = 'github' WHERE id = {id}").update().await?;
    deliver(&app, &web, &secret, "Merge Request Hook", &merged).await.assert_status(401);
    let unknown = app
        .post(format!("/webhooks/gitlab/{}", laravel::str::uuid7()))
        .with_ip(GITLAB)
        .header("x-gitlab-token", secret.as_str())
        .body("{}")
        .await;
    unknown.assert_status(401);
    Ok(())
}

/// Review of #683: a hook set up on another GitLab project, even with this project's secret, acts on nothing here; a
/// delivery acted on once is a duplicate when it comes again; relinking makes a new secret and refuses the old one.
#[laravel::test(app = gitlab)]
async fn only_the_linked_repository_s_deliveries_count_once_each(app: Application) -> laravel::Result<()> {
    let (ada, _, web) = linked().await?;
    let (id, secret) = (web.id, app::forge::gitlab_webhook::secret(&web).await?);
    let merges = || async move {
        db::query!("SELECT COUNT(*) FROM merges WHERE project_id = {id}")
            .scalar::<i64>()
            .await
            .map(Option::unwrap_or_default)
    };
    let mut other = mr("merge", json!({ "source_project_id": 10, "target_project_id": 10 }));
    other["project"] = json!({ "id": 10, "path_with_namespace": "acme/other" });
    deliver(&app, &web, &secret, "Merge Request Hook", &other)
        .await
        .assert_ok()
        .assert_json_path("ignored", "not the linked repository's");
    assert_eq!(merges().await?, 0);

    let once = |uuid: &'static str| {
        app.post(format!("/webhooks/gitlab/{}", web.pid))
            .with_ip(GITLAB)
            .header("x-gitlab-event", "Merge Request Hook")
            .header("x-gitlab-token", secret.as_str())
            .header("x-gitlab-event-uuid", uuid)
            .header("content-type", "application/json")
            .body(mr("merge", json!({})).to_string())
    };
    once("e1").await.assert_ok().assert_json_path("dispatched", "merged");
    once("e1").await.assert_ok().assert_json_path("duplicate", "acted on already");
    assert_eq!(merges().await?, 1);

    // Relinked to another GitLab project: a fresh secret, the old one refused
    let user_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({user_id}, 'gitlab', '', '2002', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let _gitlab = client::fake()
        .with(
            "gitlab.com/api/v4/projects/acme%2Fother",
            json!({ "id": 10, "permissions": { "project_access": { "access_level": 30 } } }),
        )
        .with("gitlab.com/api/v4/projects/acme%2Fother/members/all/2002", json!({ "access_level": 40 }));
    let relinked = app::forge::link::link_repository(web, &ada, "https://gitlab.com/acme/other", None, false).await?;
    deliver(&app, &relinked, &secret, "Merge Request Hook", &other).await.assert_status(401);
    let fresh = app::forge::gitlab_webhook::secret(&relinked).await?;
    assert_ne!(fresh, secret);
    deliver(&app, &relinked, &fresh, "Merge Request Hook", &other)
        .await
        .assert_ok()
        .assert_json_path("dispatched", "merged");
    Ok(())
}

#[laravel::test(app = gitlab)]
async fn the_settings_page_shows_the_secret_to_admins_only(app: Application) -> laravel::Result<()> {
    let (ada, bob, web) = linked().await?;
    let path = "/api/ui/orgs/acme/projects/web";
    let as_ada = app.get(path).acting_as(&ada).await.assert_ok().json().clone();
    let hook = &as_ada["gitlab_webhook"];
    assert_eq!(hook["url"], app::forge::gitlab_webhook::url(&web));
    assert_eq!(hook["secret"].as_str().map(str::len), Some(40));
    let as_bob = app.get(path).acting_as(&bob).await.assert_ok().json().clone();
    assert_eq!(as_bob["gitlab_webhook"]["secret"], serde_json::Value::Null);

    // Sealed with an app key that's gone: a new secret, and the hook no longer shown as working (review of #683)
    let id = web.id;
    db::query!(
        "UPDATE projects SET gitlab_webhook_secret_enc = 'sealed-elsewhere', forge_webhook_at = now() WHERE id = {id}"
    )
    .update()
    .await?;
    let after = app.get(path).acting_as(&ada).await.assert_ok().json().clone();
    let fresh = after["gitlab_webhook"]["secret"].as_str().unwrap_or_default().to_string();
    assert!(fresh.len() == 40 && Some(fresh.as_str()) != hook["secret"].as_str(), "{after}");
    assert!(after["project"]["forge_webhook_at"].is_null(), "{after}");
    Ok(())
}

#[laravel::test(app = gitlab)]
async fn the_bot_adds_the_hook_as_a_maintainer(app: Application) -> laravel::Result<()> {
    let (ada, bob, web) = linked().await?;
    let path = "/api/ui/orgs/acme/projects/web/gitlab-webhook";
    let project = |level: i64| json!({ "id": 9, "permissions": { "project_access": { "access_level": level } } });
    // A member can't; the bot as a Developer can't, and the answer says what to do
    app.post(path).acting_as(&bob).json(json!({})).await.assert_status(403);
    let developer = client::fake().with("gitlab.com/api/v4/projects/acme%2Fweb", project(30));
    let refused = app.post(path).acting_as(&ada).json(json!({})).await;
    refused.assert_status(400);
    assert!(refused.text().contains("make @visualci a Maintainer of acme/web"), "{}", refused.text());
    drop(developer);

    let maintainer = client::fake()
        .with("gitlab.com/api/v4/projects/acme%2Fweb/hooks?per_page=100", json!([]))
        .with("gitlab.com/api/v4/projects/acme%2Fweb/hooks", json!({ "id": 5 }))
        .with("gitlab.com/api/v4/projects/acme%2Fweb/hooks/5/test/push_events", json!({}))
        .with("gitlab.com/api/v4/projects/acme%2Fweb", project(40));
    let added = app.post(path).acting_as(&ada).json(json!({})).await;
    added.assert_ok();
    // Adding it isn't proof it works: GitLab's test delivery is (review of #683)
    assert!(added.json()["forge_webhook_at"].is_null(), "{}", added.text());
    let sent: Vec<String> = maintainer.sent().iter().map(|r| format!("{} {}", r.method(), r.url())).collect();
    assert!(sent.iter().any(|r| r.starts_with("POST") && r.ends_with("/hooks/5/test/push_events")), "{sent:?}");
    let created = maintainer.sent().into_iter().find(|r| r.method() == "POST").expect("the hook created");
    let body: serde_json::Value = created.json()?;
    let secret = app::forge::gitlab_webhook::secret(&web).await?;
    assert_eq!(body["url"], app::forge::gitlab_webhook::url(&web));
    assert_eq!(
        (body["token"].as_str(), body["merge_requests_events"].clone(), body["push_events"].clone()),
        (Some(secret.as_str()), json!(true), json!(true))
    );
    drop(maintainer);

    // A hook at that URL already: its secret is set again, not a second hook
    let url = app::forge::gitlab_webhook::url(&web);
    let again = client::fake()
        .with("gitlab.com/api/v4/projects/acme%2Fweb/hooks/5", json!({ "id": 5 }))
        .with("gitlab.com/api/v4/projects/acme%2Fweb/hooks/5/test/push_events", json!({}))
        .with("gitlab.com/api/v4/projects/acme%2Fweb/hooks?per_page=100", json!([{ "id": 5, "url": url }]))
        .with("gitlab.com/api/v4/projects/acme%2Fweb", project(40));
    app.post(path).acting_as(&ada).json(json!({})).await.assert_ok();
    let sent: Vec<String> = again.sent().iter().map(|r| format!("{} {}", r.method(), r.url())).collect();
    assert!(sent.iter().any(|r| r.starts_with("PUT")), "{sent:?}");
    assert!(sent.iter().all(|r| !r.starts_with("POST") || r.ends_with("/test/push_events")), "{sent:?}");
    drop(again);

    // GitLab refuses it (a 403 from a protected setting): the answer says so, not a 500
    let _refusing = client::fake()
        .with("gitlab.com/api/v4/projects/acme%2Fweb/hooks?per_page=100", json!([]))
        .with("gitlab.com/api/v4/projects/acme%2Fweb/hooks", client::response().status(403).json(json!({})))
        .with("gitlab.com/api/v4/projects/acme%2Fweb", project(40));
    let refused = app.post(path).acting_as(&ada).json(json!({})).await;
    refused.assert_status(400);
    assert!(refused.text().contains("GitLab refused to add the webhook (HTTP 403)"), "{}", refused.text());
    Ok(())
}

/// Review of #683: a fast-forward merge carries its approvals at the commit GitLab merged it as, or its last commit
/// when the API can't say; a retry with GitLab's Idempotency-Key is a duplicate however its event UUID changed, and
/// only in its own project; a body over 2 MB is refused once the secret is checked.
#[laravel::test(app = gitlab)]
async fn fast_forwards_retries_and_large_bodies(app: Application) -> laravel::Result<()> {
    let (_, _, web) = linked().await?;
    let (id, secret) = (web.id, app::forge::gitlab_webhook::secret(&web).await?);
    let commits = || async move {
        let rows = db::query!("SELECT merge_commit FROM merges WHERE project_id = {id} ORDER BY merge_commit")
            .select()
            .await?;
        rows.iter().map(|r| r.try_get::<String>("merge_commit")).collect::<laravel::Result<Vec<String>>>()
    };
    let ff = |iid: i64| mr("merge", json!({ "merge_commit_sha": null, "squash_commit_sha": null, "iid": iid }));
    let send = |body: serde_json::Value, key: &'static str, uuid: &'static str| {
        app.post(format!("/webhooks/gitlab/{}", web.pid))
            .with_ip(GITLAB)
            .header("x-gitlab-event", "Merge Request Hook")
            .header("x-gitlab-token", secret.as_str())
            .header("idempotency-key", key)
            .header("x-gitlab-event-uuid", uuid)
            .header("content-type", "application/json")
            .body(body.to_string())
    };
    let api = client::fake()
        .with("gitlab.com/api/v4/projects/9/merge_requests/7", json!({ "merged_commit_sha": "r1" }))
        .with("gitlab.com/api/v4/projects/9/merge_requests/8", client::response().status(404).json(json!({})))
        .with("gitlab.com/api/v4/projects/9/merge_requests/9", client::failed_connection());
    send(ff(7), "k1", "u1").await.assert_ok().assert_json_path("dispatched", "merged");
    send(ff(7), "k1", "u2").await.assert_ok().assert_json_path("duplicate", "acted on already");
    send(ff(8), "k2", "u3").await.assert_ok().assert_json_path("dispatched", "merged");
    // GitLab's API unreachable: the delivery goes on with the merge request's last commit
    let mut unreachable = ff(9);
    unreachable["object_attributes"]["last_commit"]["id"] = json!("h2");
    send(unreachable, "k3", "u4").await.assert_ok().assert_json_path("dispatched", "merged");
    assert_eq!(commits().await?, ["h1", "h2", "r1"]);
    // A key of any length is claimed (hashed), not a 500 from the claims table's index
    let long: &'static str = Box::leak("k".repeat(5000).into_boxed_str());
    send(ff(7), long, "u5").await.assert_ok();
    drop(api);

    // Over 2 MB: refused by its declared length, with or without the secret, before anything is looked up or read
    let big = "x".repeat(app::forge::gitlab_webhook::MAX_BODY + 1);
    for token in ["wrong", secret.as_str()] {
        let large = app
            .post(format!("/webhooks/gitlab/{}", web.pid))
            .with_ip(GITLAB)
            .header("x-gitlab-event", "Push Hook")
            .header("x-gitlab-token", token)
            .body(big.clone())
            .await;
        large.assert_status(413);
    }
    Ok(())
}

/// A body that sends `chunks` megabytes, then waits for ever when `stall`, else ends.
struct Chunks {
    left: usize,
    stall: bool,
}

impl laravel::stream::Stream for Chunks {
    type Item = Result<axum::body::Bytes, std::io::Error>;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        if self.left == 0 {
            return if self.stall { std::task::Poll::Pending } else { std::task::Poll::Ready(None) };
        }
        self.left -= 1;
        std::task::Poll::Ready(Some(Ok(axum::body::Bytes::from(vec![b' '; 1024 * 1024]))))
    }
}

/// Review of #683: a body with no declared length is stopped at 2 MB as it arrives, and one project's stalled bodies
/// hold only its own share of GitLab's budget: another project's delivery is read at once.
#[laravel::test(app = gitlab)]
async fn a_streamed_body_is_capped_and_one_project_cannot_hold_the_budget(_app: Application) -> laravel::Result<()> {
    use app::forge::gitlab_webhook::{READS_PER_PROJECT, read_delivery};
    // Ids no fixture makes: the places are process-wide, and other tests' projects start at 1
    const STALLED: i64 = i64::MAX - 1;
    const OTHER: i64 = i64::MAX - 2;
    let body = |left, stall| axum::body::Body::from_stream(Chunks { left, stall });
    assert_eq!(read_delivery(STALLED, body(3, false), None).await.err(), Some("too large"));
    let stalled: Vec<_> =
        (0..READS_PER_PROJECT).map(|_| tokio::spawn(read_delivery(STALLED, body(1, true), None))).collect();
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    // Full for longer than a delivery waits: busy, after the wait
    let started = std::time::Instant::now();
    assert_eq!(
        read_delivery(STALLED, body(1, false), None).await.err(),
        Some("busy"),
        "the stalled project's share is in use"
    );
    assert!(started.elapsed() >= std::time::Duration::from_secs(app::forge::gitlab_webhook::PLACE_WAIT_SECONDS));
    let started = std::time::Instant::now();
    let other = read_delivery(OTHER, axum::body::Body::from(r#"{"object_kind":"merge_request"}"#), None).await;
    assert_eq!(other.map(|(b, _)| b.len()).ok(), Some(31));
    assert!(started.elapsed() < std::time::Duration::from_secs(1), "{:?}", started.elapsed());
    // A place given back while a delivery waits: it's read (GitLab doesn't retry a 503)
    let waiting = tokio::spawn(read_delivery(STALLED, axum::body::Body::from("{}"), None));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let mut stalled = stalled.into_iter();
    if let Some(first) = stalled.next() {
        first.abort();
    }
    let read = waiting.await.map_err(|e| laravel::Error::msg(e.to_string()))?;
    assert_eq!(read.map(|(b, _)| b.len()).ok(), Some(2));
    for s in stalled {
        s.abort();
    }
    Ok(())
}

/// Whether the current hour has a mark of `kind` ("refused" or "accepted") for GitLab (`forge::webhook_senders`).
async fn marked(kind: &str) -> bool {
    let hour = laravel::now().timestamp().as_second().div_euclid(3600);
    laravel::cache::get::<bool>(&format!("webhooks:gitlab:{kind}:{hour}")).await.ok().flatten() == Some(true)
}

/// A project's own secret sent from outside gitlab.com's webhook addresses is refused before its body is read, and
/// marks the hour for the alert on changed addresses. A wrong secret from outside is refused as before and marks
/// nothing, so a scanner never fires the alert. Through a proxy that isn't trusted (a private address) nothing is
/// refused, whatever the address.
#[laravel::test(app = gitlab)]
async fn a_delivery_from_outside_gitlab_com_s_addresses_is_refused(app: Application) -> laravel::Result<()> {
    let (_, _, web) = linked().await?;
    let secret = app::forge::gitlab_webhook::secret(&web).await?;
    let push = json!({ "ref": "refs/heads/main", "after": "abc", "project": { "id": 9 } });
    let stranger = [203, 0, 113, 9];
    deliver_from(&app, stranger, &web, "wrong", "Push Hook", &push).await.assert_status(401);
    assert!(!marked("refused").await, "a wrong secret marks nothing");
    deliver_from(&app, stranger, &web, &secret, "Push Hook", &push).await.assert_status(403);
    assert!(!marked("refused").await, "one refusal could be a stranger with a leaked secret");
    for _ in 1..app::forge::webhook_senders::REPEATS {
        deliver_from(&app, stranger, &web, &secret, "Push Hook", &push).await.assert_status(403);
    }
    assert!(marked("refused").await, "repeated from one network: gitlab.com's new addresses, perhaps");
    let id = web.id;
    let seen: Option<bool> =
        db::query!("SELECT forge_webhook_at IS NOT NULL FROM projects WHERE id = {id}").scalar().await?;
    assert_eq!(seen, Some(false), "a refused delivery isn't read");
    // An untrusted proxy in front: read, never refused
    deliver_from(&app, [10, 42, 4, 7], &web, &secret, "Push Hook", &push).await.assert_ok();
    assert!(!marked("accepted").await, "only gitlab.com's own addresses count as accepted");
    deliver(&app, &web, &secret, "Push Hook", &push).await.assert_ok();
    assert!(marked("accepted").await);
    // A repository on another GitLab: it sends from wherever it runs, so nothing is refused
    db::query!("UPDATE projects SET repository_url = 'https://gitlab.example.com/acme/web' WHERE id = {id}")
        .update()
        .await?;
    deliver_from(&app, stranger, &web, &secret, "Push Hook", &push).await.assert_ok();
    Ok(())
}
