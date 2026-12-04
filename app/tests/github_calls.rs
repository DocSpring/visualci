//! Every request handler makes a fixed number of GitHub calls, whatever the organization's size (sc-9124). The
//! application's HTTP client counts each request's calls (`forge::calls`): under `APP_ENV=testing` a request over its
//! budget answers 500 saying so, so a handler that loops over a GitHub list fails whichever test reaches it. Here: such
//! a handler fails, one within its budget doesn't, and the routes that read GitHub stay within theirs on fixtures sized
//! like a large organization (hundreds of repositories, paged).

use app::forge::calls::{DEFAULT_BUDGET, SIGN_IN_BUDGET, SIGN_IN_SYNC_BUDGET};
use app::forge::github::{SIGN_IN_PAGES_PER_INSTALLATION, SIGN_IN_REPOSITORY_PAGES};
use app::forge::sign_in_sync::{self, State, SyncGithubAccess};
use hmac::{Hmac, Mac};
use laravel::auth::social::{self, Provider};
use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;
use sha2::Sha256;

const SECRET: &str = "github-webhook-test";

fn app_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        use base64::Engine;
        use rsa::pkcs1::EncodeRsaPrivateKey;
        let key = rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048).expect("a key");
        let pem = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("its PEM");
        base64::engine::general_purpose::STANDARD.encode(pem.as_bytes())
    })
}

/// A handler that pages through a GitHub list in the request, as `/github/setup` did before #153.
async fn pages_through_everything() -> laravel::Result<String> {
    let mut repositories = 0;
    for page in 1..=10 {
        let response = client::get(format!("https://api.github.com/installation/repositories?page={page}")).await?;
        let body: serde_json::Value = response.json()?;
        repositories += body["repositories"].as_array().map_or(0, Vec::len);
    }
    Ok(format!("{repositories} repositories"))
}

/// A handler that makes a few calls, within the default budget.
async fn a_few_calls() -> laravel::Result<String> {
    for _ in 0..DEFAULT_BUDGET {
        client::get("https://api.github.com/app").await?;
    }
    // Calls elsewhere don't count
    client::get("https://example.com/").await?;
    Ok("ok".into())
}

fn github() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITHUB_WEBHOOK_SECRET", SECRET),
            ("VISUALCI_GITHUB_APP_ID", "1"),
            ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key()),
        ])
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get("/test/pages-through-everything", pages_through_everything);
                route.get("/test/a-few-calls", a_few_calls);
            });
        })
        .create()
}

#[laravel::test(app = github)]
async fn a_handler_that_loops_over_a_github_list_fails(app: Application) -> laravel::Result<()> {
    let _github = client::fake().with("api.github.com/*", json!({ "repositories": [{ "id": 1 }] }));
    let r = app.get("/test/pages-through-everything").await;
    r.assert_status(500);
    let text = r.text();
    assert!(text.contains("made 10 GitHub calls, over its budget of 5"), "{text}");

    app.get("/test/a-few-calls").await.assert_ok().assert_see("ok");
    Ok(())
}

/// A page of `count` repositories numbered from `first`, for installation `owner`.
fn page_of(owner: &str, first: usize, count: usize, total: usize) -> serde_json::Value {
    let repositories: Vec<serde_json::Value> = (first..first + count)
        .map(|n| {
            json!({ "id": 10_000_000 + n, "full_name": format!("{owner}/repo-{n}"), "private": true,
                    "permissions": { "admin": true, "maintain": true, "push": true, "pull": true } })
        })
        .collect();
    json!({ "total_count": total, "repositories": repositories })
}

/// The `page` a request asked for.
fn page_asked(url: &str) -> usize {
    url.split(['?', '&']).find_map(|p| p.strip_prefix("page=")).and_then(|p| p.parse().ok()).unwrap_or(1)
}

/// The GitHub fakes for someone in four large organizations (250, 5,000, 5,000 and 300 repositories through the App),
/// each page of repositories taking `delay`.
fn four_organizations(delay: std::time::Duration) -> client::HttpFake {
    let sizes = [("acme", 250usize), ("huge", 5000), ("huger", 5000), ("late", 300)];
    let mut github = client::fake().with(
        "api.github.com/user/emails*",
        json!([{ "email": "ada@example.com", "primary": true, "verified": true }]),
    );
    for (i, (owner, size)) in sizes.iter().enumerate() {
        let (owner, size) = (owner.to_string(), *size);
        github = github.with(
            &format!("api.github.com/user/installations/{}/repositories*", i + 1),
            move |r: &client::Request| {
                std::thread::sleep(delay);
                let page = page_asked(r.url());
                let first = (page - 1) * 100;
                page_of(&owner, first, size.saturating_sub(first).min(100), size)
            },
        );
    }
    let installations: Vec<serde_json::Value> = sizes
        .iter()
        .enumerate()
        .map(|(i, (owner, _))| {
            json!({ "id": i + 1, "account": { "id": 5000 + i, "login": owner, "type": "Organization" } })
        })
        .collect();
    github.with("api.github.com/user/installations*", json!({ "installations": installations }))
}

fn ada() -> social::SocialFake {
    social::fake().with(
        Provider::GITHUB,
        social::User::fake("gh-1").name("Ada").raw(json!({ "login": "ada" })).verified_email("ada@example.com"),
    )
}

async fn ada_id() -> laravel::Result<i64> {
    db::query!("SELECT user_id FROM identities WHERE forge_user_id = 'gh-1'")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("no user for gh-1"))
}

/// The callback reads who they are and redirects: at most the verified addresses (for someone new; with the code
/// exchange and `/user`, three calls), none for someone signing in again, and well under a second even when every
/// page of their repositories is slow, since a queued job lists those (4 Dec 2026: the callback took 6.3 s).
#[laravel::test(app = github)]
async fn a_sign_in_redirects_at_once_and_queues_the_listing(app: Application) -> laravel::Result<()> {
    let jobs = laravel::queue::fake();
    let github = four_organizations(std::time::Duration::from_millis(300));
    let _social = ada();

    let started = std::time::Instant::now();
    app.get("/auth/github/callback").await.assert_redirect();
    let elapsed = started.elapsed();
    assert!(elapsed < std::time::Duration::from_secs(1), "the callback took {elapsed:?}");
    let urls: Vec<String> = github.sent().iter().map(|r| r.url().to_string()).collect();
    assert!(urls.len() <= SIGN_IN_BUDGET as usize, "{urls:?}");
    assert!(urls.iter().all(|u| u.contains("/user/emails")), "{urls:?}");
    jobs.assert_pushed_times::<SyncGithubAccess>(1);
    let user = ada_id().await?;
    assert_eq!(sign_in_sync::state(user).await?, State::Syncing);

    // Signing in again: no GitHub call of its own
    let before = github.sent().len();
    app.get("/auth/github/callback").await.assert_redirect();
    assert_eq!(github.sent().len(), before, "signing in again made GitHub calls");
    jobs.assert_pushed_times::<SyncGithubAccess>(2);
    Ok(())
}

/// The listing after a sign-in (run inline here): a fixed number of GitHub calls, the repositories listed up to the
/// caps in one statement each, every installation recorded, and the listing marked done.
#[laravel::test(app = github)]
async fn the_listing_after_a_sign_in_reaching_thousands_of_repositories_stays_within_its_budget(
    app: Application,
) -> laravel::Result<()> {
    let github = four_organizations(std::time::Duration::ZERO);
    let _social = ada();

    app.get("/auth/github/callback").await.assert_redirect();
    let calls = github.sent().len();
    // The addresses in the callback, then the listing's installations and every page of its cap
    assert_eq!(calls, 1 + SIGN_IN_SYNC_BUDGET as usize, "{calls} GitHub calls");
    let listed: Vec<(String, i64)> = db::query!(
        "SELECT installation_id, COUNT(*) AS n FROM user_repositories GROUP BY installation_id ORDER BY installation_id"
    )
    .select()
    .await?
    .iter()
    .map(|r| Ok((r.try_get("installation_id")?, r.try_get("n")?)))
    .collect::<laravel::Result<_>>()?;
    let error: Option<String> =
        db::query!("SELECT github_sync_error FROM users WHERE github_sync_error IS NOT NULL").scalar().await?;
    assert_eq!(error, None, "the listing failed");
    let per = i64::from(SIGN_IN_PAGES_PER_INSTALLATION) * 100;
    // A first page each, then the pages left in order: 2 more for acme, 9 for huge, the rest for huger, none for late
    let left = (i64::from(SIGN_IN_REPOSITORY_PAGES) - 4 - 2 - (i64::from(SIGN_IN_PAGES_PER_INSTALLATION) - 1)) * 100;
    assert_eq!(
        listed,
        vec![("1".into(), 250), ("2".into(), per), ("3".into(), 100 + left), ("4".into(), 100)],
        "{listed:?}"
    );
    let recorded: Option<i64> = db::query!("SELECT COUNT(*) FROM user_installations").scalar().await?;
    assert_eq!(recorded, Some(4), "every installation recorded, repositories listed or not");
    assert_eq!(sign_in_sync::state(ada_id().await?).await?, State::Done);
    Ok(())
}

/// A listing GitHub fails says so (the picker offers a retry), and leaves what the last sign-in listed; one whose token
/// from signing in is gone asks them to sign in again.
#[laravel::test(app = github)]
async fn a_failed_listing_says_so_and_keeps_the_last_one(app: Application) -> laravel::Result<()> {
    let _social = ada();
    {
        let _github = four_organizations(std::time::Duration::ZERO);
        app.get("/auth/github/callback").await.assert_redirect();
    }
    let user = ada_id().await?;
    let before: Option<i64> = db::query!("SELECT COUNT(*) FROM user_repositories").scalar().await?;
    {
        let _github = client::fake().with("api.github.com/user/installations*", client::response().status(502));
        app.get("/auth/github/callback").await.assert_redirect();
    }
    assert_eq!(sign_in_sync::state(user).await?, State::Failed);
    let after: Option<i64> = db::query!("SELECT COUNT(*) FROM user_repositories").scalar().await?;
    assert_eq!(after, before, "a failed listing keeps the last one");

    // Their token gone: the retry asks them to sign in again
    app::forge::github::forget_user_token(user).await;
    let ada = app::models::User::find_or_fail(user).await?;
    let r = app
        .post("/api/ui/github/sync")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .header("accept", "application/json")
        .json(json!({}))
        .await;
    r.assert_status(409);
    assert!(r.text().contains("sign_in_again"), "{}", r.text());
    Ok(())
}

/// An installation's delivery listing 300 repositories, some linked: one query for them all, and one GitHub call
/// (whether the installation exists) only because a project changes.
#[laravel::test(app = github)]
async fn an_installation_delivery_with_hundreds_of_repositories_makes_one_call(
    app: Application,
) -> laravel::Result<()> {
    let org = app::testing::fixtures::organization("acme").await?;
    let org_id = org.id;
    for n in 0..3 {
        let (slug, url, id) =
            (format!("p{n}"), format!("https://github.com/acme/repo-{n}"), (10_000_000 + n).to_string());
        db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, created_at, \
               updated_at) VALUES (gen_random_uuid(), {org_id}, {slug}, {slug}, 'github', {url}, {id}, now(), now())"
        )
        .insert()
        .await?;
    }
    let github = client::fake().with("api.github.com/app/installations/7", json!({ "id": 7 }));
    let repositories: Vec<serde_json::Value> = page_of("acme", 0, 300, 300)["repositories"].as_array().unwrap().clone();
    let body = json!({ "action": "created", "installation": { "id": 7, "account": { "id": 5005, "login": "acme",
                       "type": "Organization" } }, "repositories": repositories })
    .to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    app.post("/webhooks/github")
        .header("x-github-event", "installation")
        .header("x-hub-signature-256", format!("sha256={}", hex::encode(mac.finalize().into_bytes())))
        .header("content-type", "application/json")
        .body(body)
        .await
        .assert_ok()
        .assert_json_path("linked", 3);
    assert_eq!(github.sent().len(), 1);
    Ok(())
}

fn github_app() -> app::config::GithubApp {
    app::config::GithubApp {
        app_id: Some("1".into()),
        private_key_base64: Some(app_key().into()),
        webhook_secret: None,
    }
}

/// Installation tokens are cached until five minutes before GitHub's expiry, so two calls within the hour mint one;
/// a 401 with the cached token forgets it, and the next call mints a new one.
#[laravel::test(app = github)]
async fn installation_tokens_are_cached_for_their_lifetime(_app: Application) -> laravel::Result<()> {
    use app::forge::github_app::{installation_token, repository_path, token_refused};
    let expires = laravel::time::Timestamp::from_second(laravel::now().timestamp().as_second() + 3600)
        .expect("a time")
        .to_string();
    let minted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = minted.clone();
    let github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", move |_: &client::Request| {
            let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            json!({ "token": format!("token-{n}"), "expires_at": expires })
        })
        .with("api.github.com/repositories/42", |r: &client::Request| {
            if r.has_header("authorization", "Bearer token-1") {
                client::response().status(401).json(json!({ "message": "Bad credentials" }))
            } else {
                client::response().json(json!({ "full_name": "acme/web" }))
            }
        });
    let first = installation_token(&github_app(), "7").await?;
    let second = installation_token(&github_app(), "7").await?;
    assert_eq!((first.as_str(), second.as_str()), ("token-1", "token-1"));
    assert_eq!(minted.load(std::sync::atomic::Ordering::SeqCst), 1, "one token minted for two calls");
    let cached: Option<String> =
        db::query!("SELECT value FROM cache WHERE key LIKE '%github:installation-token:7'").scalar().await?;
    assert!(cached.is_some_and(|v| !v.contains("token-1")), "cached encrypted");

    // GitHub refuses it: forgotten, and the next call mints another
    assert!(repository_path(&first, "42").await.is_err());
    let third = installation_token(&github_app(), "7").await?;
    assert_eq!(third, "token-2");
    assert_eq!(repository_path(&third, "42").await?.as_deref(), Some("acme/web"));
    token_refused("not-a-cached-token").await;
    assert_eq!(installation_token(&github_app(), "7").await?, "token-2");
    assert_eq!(github.sent().iter().filter(|r| r.url().ends_with("/access_tokens")).count(), 2);
    Ok(())
}
