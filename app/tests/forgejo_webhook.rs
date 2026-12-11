//! A Forgejo repository's webhook (sc-8518): deliveries checked against the project's own secret (an HMAC of the
//! body), read into the domain's forge events once each, the secret shown only to admins, and the hook added in one
//! click: with VisualCI's own access when it's an admin, else with the admin's one-time authorization.

use app::forge::forgejo_webhook::{ForgejoEvent, read_event, signed};
use app::models::{Project, User};
use app::testing::fixtures;
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

fn forgejo() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_FORGEJO_BOT_TOKEN", "bot-token")
        .with_env("FORGEJO_CLIENT_ID", "sign-in-id")
        .with_env("FORGEJO_CLIENT_SECRET", "sign-in-secret")
        .with_env("FORGEJO_HOOKS_CLIENT_ID", "hooks-id")
        .with_env("FORGEJO_HOOKS_CLIENT_SECRET", "hooks-secret")
        .create()
}

/// Ada, admin of `acme`, and Bob, a member; `web` linked to codeberg.org/acme/web (repository 9) through the bot.
async fn linked() -> laravel::Result<(User, User, Project)> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let bob = create!(User { pid: laravel::str::uuid7(), name: "Bob", email: "bob@example.com", staff: false }).await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    fixtures::member(&org, &bob, "member").await?;
    let web = fixtures::project(&org, "web").await?;
    let id = web.id;
    db::query!(
        "UPDATE projects SET forge = 'forgejo', forge_installation = 'bot', repository_id = '9', \
           repository_url = 'https://codeberg.org/acme/web' WHERE id = {id}"
    )
    .update()
    .await?;
    Ok((ada, bob, Project::find_or_fail(id).await?))
}

/// A pull request delivery for repository 9, its head on `head_repo` (9 unless it's a fork's).
fn pr(action: &str, merged: bool, head_repo: i64) -> serde_json::Value {
    json!({
        "action": action,
        "repository": { "id": 9, "full_name": "acme/web" },
        "pull_request": {
            "number": 7, "merged": merged, "merge_commit_sha": if merged { json!("m1") } else { json!(null) },
            "head": { "ref": "feature", "sha": "h1", "repo": { "id": head_repo } },
            "base": { "ref": "main", "repo": { "id": 9 } },
        },
    })
}

#[test]
fn deliveries_read_as_forge_events() {
    assert_eq!(
        read_event("pull_request", &pr("closed", true, 9)),
        ForgejoEvent::Merged {
            head: "feature".into(),
            base: "main".into(),
            merge_commit: "m1".into(),
            head_sha: Some("h1".into())
        }
    );
    // A fast-forward names no merge commit of its own: the pull request's last commit is what the branch has
    let mut ff = pr("closed", true, 9);
    ff["pull_request"]["merge_commit_sha"] = json!("");
    assert!(
        matches!(read_event("pull_request", &ff), ForgejoEvent::Merged { merge_commit, .. } if merge_commit == "h1")
    );
    assert_eq!(
        read_event("pull_request", &pr("closed", false, 9)),
        ForgejoEvent::Closed { branch: "feature".into(), why: "pull_request" }
    );
    assert_eq!(
        read_event("pull_request", &pr("reopened", false, 9)),
        ForgejoEvent::Reopened { branch: "feature".into() }
    );
    for ignored in [pr("closed", true, 10), pr("opened", false, 9), pr("synchronized", false, 9)] {
        assert!(matches!(read_event("pull_request", &ignored), ForgejoEvent::Ignored(_)), "{ignored}");
    }
    assert_eq!(
        read_event("delete", &json!({ "ref": "feature", "ref_type": "branch" })),
        ForgejoEvent::Closed { branch: "feature".into(), why: "branch_deleted" }
    );
    assert!(matches!(read_event("delete", &json!({ "ref": "v1", "ref_type": "tag" })), ForgejoEvent::Ignored(_)));
    assert!(matches!(read_event("push", &json!({})), ForgejoEvent::Ignored(_)));
}

fn sign(secret: &str, body: &str) -> String {
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("any key");
    mac.update(body.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

#[test]
fn a_signature_is_the_body_s_hmac() {
    let good = sign("s3cret", "{}");
    assert!(signed("s3cret", b"{}", &good));
    assert!(!signed("s3cret", b"{ }", &good), "another body");
    assert!(!signed("other", b"{}", &good), "another secret");
    assert!(!signed("s3cret", b"{}", "not hex"));
}

async fn deliver(
    app: &Application,
    project: &Project,
    secret: &str,
    kind: &str,
    body: &serde_json::Value,
) -> TestResponse {
    deliver_once(app, project, secret, kind, body, "").await
}

async fn deliver_once(
    app: &Application,
    project: &Project,
    secret: &str,
    kind: &str,
    body: &serde_json::Value,
    delivery: &str,
) -> TestResponse {
    let body = body.to_string();
    let mut request = app
        .post(format!("/webhooks/forgejo/{}", project.pid))
        .header("x-gitea-event", kind)
        .header("x-gitea-signature", sign(secret, &body))
        .header("content-type", "application/json");
    if !delivery.is_empty() {
        request = request.header("x-gitea-delivery", delivery);
    }
    request.body(body).await
}

#[laravel::test(app = forgejo)]
async fn a_merged_pull_request_carries_its_approvals_once_signed(app: Application) -> laravel::Result<()> {
    let (_, _, web) = linked().await?;
    let merged = pr("closed", true, 9);
    // No secret yet: refused, as for an unknown project
    deliver(&app, &web, "anything", "pull_request", &merged).await.assert_status(401);
    let secret = app::forge::gitlab_webhook::secret(&web).await?;
    deliver(&app, &web, "wrong", "pull_request", &merged).await.assert_status(401);
    let id = web.id;
    let seen = || async move {
        db::query!("SELECT forge_webhook_at IS NOT NULL FROM projects WHERE id = {id}").scalar::<bool>().await
    };
    assert_eq!(seen().await?, Some(false), "a refused delivery doesn't count");

    deliver_once(&app, &web, &secret, "pull_request", &merged, "d1")
        .await
        .assert_ok()
        .assert_json_path("dispatched", "merged");
    deliver_once(&app, &web, &secret, "pull_request", &merged, "d1")
        .await
        .assert_ok()
        .assert_json_path("duplicate", "acted on already");
    let merges: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM merges WHERE project_id = {id} AND head_branch = 'feature' AND base_branch = 'main' \
           AND merge_commit = 'm1'"
    )
    .scalar()
    .await?;
    assert_eq!(merges, Some(1));
    assert_eq!(seen().await?, Some(true), "the settings page says it works");

    // Forgejo's test delivery (a push) is verified and ignored
    let test = json!({ "ref": "refs/heads/main", "repository": { "id": 9 } });
    deliver(&app, &web, &secret, "push", &test)
        .await
        .assert_ok()
        .assert_json_path("ignored", "not an event VisualCI uses");
    // Another repository's hook, even with this secret, acts on nothing here
    let mut other = pr("closed", true, 10);
    other["repository"] = json!({ "id": 10, "full_name": "acme/other" });
    deliver(&app, &web, &secret, "pull_request", &other)
        .await
        .assert_ok()
        .assert_json_path("ignored", "not the linked repository's");
    // A deleted branch closes its builds
    let deleted = json!({ "ref": "feature", "ref_type": "branch", "repository": { "id": 9 } });
    deliver(&app, &web, &secret, "delete", &deleted).await.assert_ok().assert_json_path("dispatched", "closed");

    // Linked to GitLab instead: refused like an unknown project
    db::query!("UPDATE projects SET forge = 'gitlab' WHERE id = {id}").update().await?;
    deliver(&app, &web, &secret, "pull_request", &merged).await.assert_status(401);
    Ok(())
}

#[laravel::test(app = forgejo)]
async fn the_settings_show_the_secret_and_the_setup_link_to_admins_only(app: Application) -> laravel::Result<()> {
    let (ada, bob, web) = linked().await?;
    let path = "/api/ui/orgs/acme/projects/web";
    let as_ada = app.get(path).acting_as(&ada).await.assert_ok().json().clone();
    let hook = &as_ada["forgejo_webhook"];
    assert_eq!(hook["url"], app::forge::forgejo_webhook::url(&web));
    assert_eq!(hook["secret"].as_str().map(str::len), Some(40));
    assert_eq!(hook["setup_url"], "/auth/forgejo-hooks?org=acme&project=web");
    assert!(as_ada["gitlab_webhook"].is_null());
    let as_bob = app.get(path).acting_as(&bob).await.assert_ok().json().clone();
    assert!(as_bob["forgejo_webhook"]["secret"].is_null() && as_bob["forgejo_webhook"]["setup_url"].is_null());
    Ok(())
}

/// One click: the bot isn't an admin (Forgejo answers 403), so the admin is sent to authorize the webhook application,
/// with `write:repository` and nothing else; back from it, their token adds the hook and Forgejo tests it.
#[laravel::test(app = forgejo)]
async fn the_admin_adds_the_hook_with_a_one_time_authorization(app: Application) -> laravel::Result<()> {
    use laravel::auth::social::{self, Provider};
    let (ada, bob, _) = linked().await?;
    let start = "/auth/forgejo-hooks?org=acme&project=web";
    let refused = client::fake()
        .with(
            "codeberg.org/api/v1/repos/acme/web/hooks*",
            client::response().status(403).json(json!({ "message": "no" })),
        )
        .prevent_stray_requests();
    let started = app.get(start).acting_as(&ada).await;
    let to = started.assert_redirect().header("location").unwrap_or_default().to_string();
    assert!(to.starts_with("https://codeberg.org/login/oauth/authorize?"), "{to}");
    assert!(to.contains("client_id=hooks-id") && to.contains("scope=write%3Arepository"), "{to}");
    drop(refused);

    let forgejo = client::fake()
        .with("codeberg.org/api/v1/repos/acme/web/hooks/5/tests", client::response().status(204))
        .with("codeberg.org/api/v1/repos/acme/web/hooks?*", json!([]))
        .with("codeberg.org/api/v1/repos/acme/web/hooks", json!({ "id": 5 }))
        .prevent_stray_requests();
    let _social = social::fake().with(Provider::from("forgejo-hooks"), social::User::fake("2002"));
    let back = app.get("/auth/forgejo-hooks/callback").acting_as(&ada).with_cookies_from(&started).await;
    assert_eq!(back.assert_redirect().header("location"), Some("/acme/web?tab=settings&hook=added"));
    let made = forgejo.sent().into_iter().find(|r| r.method() == "POST" && r.url().ends_with("/hooks"));
    let made = made.expect("the hook was made");
    let auth = made.header("authorization").unwrap_or_default().to_string();
    assert!(auth.ends_with("fake-token"), "with the admin's one-time token: {auth}");
    let body: serde_json::Value = serde_json::from_slice(made.body()).unwrap_or_default();
    assert_eq!(body["type"], "gitea");
    assert_eq!(body["events"], json!(["pull_request", "delete"]));
    assert_eq!(body["config"]["content_type"], "json");

    // A member isn't sent anywhere
    let as_bob = app.get(start).acting_as(&bob).await;
    assert_eq!(as_bob.assert_redirect().header("location"), Some("/acme/web?tab=settings&hook=failed"));
    Ok(())
}
