//! The GitHub App is public, so anyone can install it and make GitHub send its webhook (sc-9144). A flood from
//! installations nobody has claimed stays cheap and bounded: bad signatures are refused before anything is read or
//! written, each unclaimed installation and all of them together are limited, their deliveries queue no jobs, write
//! nothing but their own installation's row, and make no GitHub calls; and a claimed installation's delivery is still
//! acted on. Anonymous OAuth client registrations are limited too.

use app::forge::events::PullRequestMerged;
use app::forge::webhooks::RecheckAccess;
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::Sha256;

const SECRET: &str = "github-webhook-test";

/// Per minute: one unclaimed installation, all unclaimed together, one claimed installation, everything.
const PER_UNCLAIMED: u32 = 3;
const UNCLAIMED_TOTAL: u32 = 30;
const PER_INSTALLATION: u32 = 200;
const TOTAL: u32 = 2000;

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

fn limited() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITHUB_WEBHOOK_SECRET", SECRET.to_string()),
            ("VISUALCI_GITHUB_APP_ID", "1".to_string()),
            ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key().to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_PER_UNCLAIMED_INSTALLATION", PER_UNCLAIMED.to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_UNCLAIMED_TOTAL", UNCLAIMED_TOTAL.to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_PER_INSTALLATION", PER_INSTALLATION.to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_TOTAL", TOTAL.to_string()),
            ("VISUALCI_OAUTH_REGISTRATIONS_PER_ADDRESS", "3".to_string()),
            ("VISUALCI_OAUTH_REGISTRATIONS_TOTAL", "5".to_string()),
        ])
        .create()
}

fn signature(body: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

async fn send(app: &Application, kind: &str, body: String, signature: Option<String>) -> TestResponse {
    let mut request = app
        .post("/webhooks/github")
        .header("x-github-event", kind)
        .header("x-github-delivery", "flood")
        .header("content-type", "application/json");
    if let Some(s) = signature {
        request = request.header("x-hub-signature-256", s);
    }
    request.body(body).await
}

async fn deliver(app: &Application, kind: &str, event: &serde_json::Value) -> TestResponse {
    let body = event.to_string();
    let s = signature(&body);
    send(app, kind, body, Some(s)).await
}

async fn count(table: &str) -> laravel::Result<i64> {
    let n: Option<i64> = match table {
        "github_installations" => db::query!("SELECT COUNT(*) FROM github_installations").scalar().await?,
        "access_rechecks" => db::query!("SELECT COUNT(*) FROM access_rechecks").scalar().await?,
        "projects" => db::query!("SELECT COUNT(*) FROM projects").scalar().await?,
        "user_repositories" => db::query!("SELECT COUNT(*) FROM user_repositories").scalar().await?,
        "oauth_clients" => db::query!("SELECT COUNT(*) FROM oauth_clients").scalar().await?,
        other => panic!("no count for {other}"),
    };
    Ok(n.unwrap_or(0))
}

/// Ada (GitHub 1001), a member through GitHub of `acme`, whose project `web` links acme/web through installation 7.
async fn claimed_installation() -> laravel::Result<i64> {
    let ada =
        create!(app::models::User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false })
            .await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let org = app::testing::fixtures::organization("acme").await?;
    let org_id = org.id;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org_id}, {ada_id}, 'member', 'github', now(), now())"
    )
    .insert()
    .await?;
    let project: i64 = db::query!(
        "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
           forge_installation, created_at, updated_at) \
         VALUES (gen_random_uuid(), {org_id}, 'web', 'Web', 'github', 'https://github.com/acme/web', '42', '7', \
           now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    Ok(project)
}

/// An unclaimed installation's account and a few hundred of its repositories, as its deliveries list them.
fn stranger(n: usize) -> (serde_json::Value, serde_json::Value, serde_json::Value) {
    let account = json!({ "id": 70_000 + n, "login": format!("stranger-{n}"), "type": "Organization" });
    let repositories: Vec<serde_json::Value> = (0..300)
        .map(|r| json!({ "id": 9_000_000 + n * 1000 + r, "full_name": format!("stranger-{n}/repo-{r}") }))
        .collect();
    let repo = repositories[0].clone();
    (account, serde_json::Value::Array(repositories), repo)
}

/// What one unclaimed installation sends: installed with 300 repositories, then repositories added, a branch deleted,
/// a failed run, membership and team changes naming Ada (a VisualCI user), and an organization member added.
fn flood_of(n: usize) -> Vec<(&'static str, serde_json::Value)> {
    let id = 1000 + n;
    let (account, repositories, repo) = stranger(n);
    let installation = json!({ "id": id, "account": account });
    vec![
        (
            "installation",
            json!({ "action": "created", "installation": installation, "sender": { "id": 70_000 + n },
                    "repositories": repositories }),
        ),
        (
            "installation_repositories",
            json!({ "action": "added", "installation": installation, "repositories_added": repositories }),
        ),
        (
            "push",
            json!({ "ref": "refs/heads/main", "deleted": true, "repository": repo, "installation": { "id": id } }),
        ),
        (
            "workflow_run",
            json!({ "action": "completed", "repository": repo, "installation": { "id": id },
                    "workflow_run": { "head_sha": "abc", "conclusion": "failure",
                      "html_url": format!("https://github.com/stranger-{n}/repo-0/actions/runs/1") } }),
        ),
        (
            "member",
            json!({ "action": "added", "member": { "id": 1001 }, "repository": repo, "installation": { "id": id } }),
        ),
        ("membership", json!({ "action": "added", "member": { "id": 1001 }, "installation": { "id": id } })),
        (
            "organization",
            json!({ "action": "member_added", "membership": { "user": { "id": 1001 } }, "installation": { "id": id } }),
        ),
        ("team", json!({ "action": "added_to_repository", "repository": repo, "installation": { "id": id } })),
        (
            "pull_request",
            json!({ "action": "closed", "repository": repo, "installation": { "id": id },
                    "pull_request": { "merged": false, "head": { "ref": "x", "repo": { "full_name": repo["full_name"] } } } }),
        ),
        ("repository", json!({ "action": "privatized", "repository": repo, "installation": { "id": id } })),
    ]
}

/// N unclaimed installations with M deliveries each, plus badly signed ones: bounded responses, rows, jobs and GitHub
/// calls, and the claimed installation's deliveries are still acted on.
#[laravel::test(app = limited)]
async fn a_flood_from_unclaimed_installations_stays_bounded(app: Application) -> laravel::Result<()> {
    const N: usize = 20;
    let project = claimed_installation().await?;
    let jobs = laravel::queue::fake();
    let events = laravel::event::fake();
    let github = client::fake()
        .with("api.github.com/app/installations/*", json!({ "id": 7 }))
        .with("api.github.com/*", client::response().status(404).json(json!({})));
    let (rows_before, rechecks_before) = (count("github_installations").await?, count("access_rechecks").await?);

    let started = std::time::Instant::now();
    let (mut accepted, mut dropped, mut refused, mut sent) = (0u32, 0u32, 0u32, 0u32);
    let mut per_installation = std::collections::HashMap::<usize, u32>::new();
    for n in 0..N {
        let deliveries = flood_of(n);
        let m = deliveries.len();
        for (kind, event) in deliveries {
            sent += 1;
            let r = deliver(&app, kind, &event).await;
            match r.status().as_u16() {
                200 => {
                    accepted += 1;
                    if kind != "installation" {
                        *per_installation.entry(n).or_default() += 1;
                    }
                }
                202 => dropped += 1,
                s => panic!("{kind} for installation {n}: {s} {}", r.text()),
            }
        }
        assert_eq!(m, 10, "M deliveries each");
        // Badly signed, unsigned and malformed: refused before anything is read, written or counted
        let forged = json!({ "action": "created", "installation": { "id": 900 + n, "account": stranger(n).0 },
                             "repositories": stranger(n).1 })
        .to_string();
        for s in [Some(signature("something else")), None, Some("sha256=zz".to_string()), Some("sha1=00".to_string())] {
            let r = send(&app, "installation", forged.clone(), s).await;
            assert_eq!(r.status().as_u16(), 401, "{}", r.text());
            refused += 1;
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    assert_eq!(sent, (N * 10) as u32);
    assert_eq!(refused, (N * 4) as u32);

    // Each count fills at once and refills evenly: what the limits allow in the time the flood took. `installation`
    // deliveries count only in the total, so every installation is recorded and can be set up.
    let allowed = |per_minute: u32| f64::from(per_minute) * (1.0 + seconds / 60.0) + 1.0;
    for (n, got) in &per_installation {
        assert!(f64::from(*got) <= allowed(PER_UNCLAIMED), "installation {n}: {got} accepted in {seconds:.1}s");
    }
    let others: u32 = per_installation.values().sum();
    assert_eq!(accepted - others, N as u32, "every installation's `installation` delivery accepted");
    assert!(f64::from(others) <= allowed(UNCLAIMED_TOTAL), "{others} accepted in {seconds:.1}s");
    assert_eq!(dropped, sent - accepted, "the rest dropped with a 202");
    assert!(dropped > 0, "the limits dropped some");

    // Nothing queued, no GitHub calls, no events: an unclaimed installation can't reach a customer's data
    jobs.assert_nothing_pushed();
    events.assert_not_dispatched::<PullRequestMerged>();
    assert_eq!(
        github.sent().len(),
        0,
        "GitHub calls: {:?}",
        github.sent().iter().map(|r| r.url().to_string()).collect::<Vec<_>>()
    );
    // Rows: at most one per installation that got through, none from forged deliveries, no projects, no rechecks
    let rows = count("github_installations").await? - rows_before;
    assert_eq!(rows, N as i64, "one row per installation");
    let forged_rows: Option<i64> =
        db::query!("SELECT COUNT(*) FROM github_installations WHERE installation_id::bigint BETWEEN 900 AND 999")
            .scalar()
            .await?;
    assert_eq!(forged_rows, Some(0));
    assert_eq!(count("projects").await?, 1, "only the claimed project");
    assert_eq!(count("access_rechecks").await?, rechecks_before);
    assert_eq!(count("user_repositories").await?, 0);
    // The limits' own rows: one per installation and the two shared counts
    let buckets: Option<i64> =
        db::query!("SELECT COUNT(*) FROM cache WHERE key LIKE '%webhooks:github%'").scalar().await?;
    assert!(buckets.unwrap_or(0) <= N as i64 + 3, "{buckets:?} rate limit rows");

    // The claimed installation is acted on as before: a merge reaches its project, a membership change queues a recheck
    let merged = json!({
        "action": "closed", "installation": { "id": 7 }, "repository": { "id": 42, "full_name": "acme/web" },
        "pull_request": { "merged": true, "merge_commit_sha": "abc123", "base": { "ref": "main" },
          "head": { "ref": "feature", "repo": { "full_name": "acme/web" } } },
    });
    deliver(&app, "pull_request", &merged).await.assert_ok().assert_json_path("dispatched", 1);
    events.assert_dispatched_where::<PullRequestMerged>(|e| e.project_id == project);
    let member = json!({ "action": "removed", "member": { "id": 1001 }, "installation": { "id": 7 },
                         "repository": { "id": 42, "full_name": "acme/web" } });
    deliver(&app, "member", &member).await.assert_ok().assert_json_path("rechecking", 1);
    jobs.assert_pushed_times::<RecheckAccess>(1);
    assert_eq!(count("access_rechecks").await?, rechecks_before + 1);
    Ok(())
}

/// A build receiving snapshots from run 9 of acme/web on `commit`.
async fn receiving(project_id: i64, commit: &str) -> laravel::Result<i64> {
    let project = app::models::Project::find_or_fail(project_id).await?;
    let params: app::domain::builds::CreateParams = serde_json::from_value(json!({
        "commit": commit, "branch": "feature", "mode": "ci",
        "environment_info": { "provider": "github", "job_url": "https://github.com/acme/web/actions/runs/9" },
    }))?;
    let build = app::domain::builds::create(&project, &params, None)
        .await
        .map_err(|e| laravel::Error::msg(format!("{e:?}")))?;
    Ok(build.id)
}

fn limits() -> app::config::Limits {
    laravel::config().get::<app::config::Limits>().cloned().expect("the limits")
}

fn github_app() -> app::config::GithubApp {
    app::config::GithubApp {
        app_id: Some("1".into()),
        private_key_base64: Some(app_key().into()),
        webhook_secret: Some(SECRET.into()),
    }
}

/// A claimed installation past its own limit loses nothing: GitHub never redelivers, so each delivery over it is kept
/// (202) and acted on once the limit allows: a failed run still closes the build it was sending.
#[laravel::test(app = limited)]
async fn a_claimed_installation_over_its_limit_has_its_deliveries_kept_and_acted_on(
    app: Application,
) -> laravel::Result<()> {
    let project = claimed_installation().await?;
    let build = receiving(project, "abc123").await?;
    let events = laravel::event::fake();
    let push = json!({ "ref": "refs/heads/main", "installation": { "id": 7 }, "repository": { "id": 42, "full_name": "acme/web" } });
    let mut statuses = std::collections::BTreeMap::<u16, u32>::new();
    for _ in 0..(PER_INSTALLATION + 5) {
        *statuses.entry(deliver(&app, "push", &push).await.status().as_u16()).or_default() += 1;
    }
    assert!(statuses.get(&200).copied().unwrap_or(0) >= PER_INSTALLATION, "{statuses:?}");
    assert!(statuses.get(&202).copied().unwrap_or(0) >= 1, "{statuses:?}");
    assert_eq!(statuses.get(&429), None, "never refused: GitHub wouldn't redeliver it");
    let run = json!({
        "action": "completed", "installation": { "id": 7 }, "repository": { "id": 42, "full_name": "acme/web" },
        "workflow_run": { "head_sha": "abc123", "conclusion": "failure",
          "html_url": "https://github.com/acme/web/actions/runs/9" },
    });
    let body = run.to_string();
    let s = signature(&body);
    let r = app
        .post("/webhooks/github")
        .header("x-github-event", "workflow_run")
        .header("x-github-delivery", "run-9")
        .header("x-hub-signature-256", s)
        .header("content-type", "application/json")
        .body(body)
        .await;
    r.assert_status(202).assert_json_path("deferred", "over the limit: kept, and acted on shortly");
    assert_eq!(app::models::Build::find_or_fail(build).await?.state, "receiving", "not yet");
    let kept: Option<i64> =
        db::query!("SELECT COUNT(*) FROM deferred_webhooks WHERE installation_id = '7'").scalar().await?;
    assert!(kept.unwrap_or(0) >= 2, "{kept:?}");
    let status = app.get("/status").await.json().clone();
    assert!(status["oldest_deferred_webhook_seconds"].as_i64().is_some(), "{status}");

    // Still over the limit: the drain keeps them
    let drained = app::forge::deliveries::drain(&github_app(), &limits()).await?;
    assert_eq!(drained.processed, 0, "{drained:?}");
    // The limit allows more again: they're acted on, the failed run's build closed
    laravel::rate_limit::clear("webhooks:github:7").await?;
    let drained = app::forge::deliveries::drain(&github_app(), &limits()).await?;
    assert!(drained.processed >= 2, "{drained:?}");
    assert_eq!(app::models::Build::find_or_fail(build).await?.state, "failed");
    events.assert_dispatched_where::<app::events::BuildChanged>(|e| e.build_id == build);
    let left: Option<i64> = db::query!("SELECT COUNT(*) FROM deferred_webhooks").scalar().await?;
    assert_eq!(left, Some(0));

    let huge = format!("{{\"pad\":\"{}\"}}", "x".repeat(26 * 1024 * 1024));
    let s = signature(&huge);
    let r = send(&app, "push", huge, Some(s)).await;
    assert_eq!(r.status().as_u16(), 413, "{}", r.status());
    Ok(())
}

fn tight_store() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITHUB_WEBHOOK_SECRET", SECRET.to_string()),
            ("VISUALCI_GITHUB_APP_ID", "1".to_string()),
            ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key().to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_PER_INSTALLATION", "1".to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_DEFERRED_PER_INSTALLATION_MB", "1".to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_DEFERRED_TOTAL_MB", "2".to_string()),
        ])
        .create()
}

/// What's kept for later is capped per installation and in total: past a cap a claimed delivery is dropped (202, an
/// error in the log), and the store stays within it.
#[laravel::test(app = tight_store)]
async fn the_deliveries_kept_for_later_stay_within_their_caps(app: Application) -> laravel::Result<()> {
    claimed_installation().await?;
    let _events = laravel::event::fake();
    let pad = "x".repeat(300 * 1024);
    let mut outcomes = std::collections::BTreeMap::<String, u32>::new();
    for n in 0..8 {
        let push = json!({ "ref": "refs/heads/main", "installation": { "id": 7 }, "pad": pad,
                           "repository": { "id": 42, "full_name": "acme/web" } });
        let body = push.to_string();
        let s = signature(&body);
        let r = app
            .post("/webhooks/github")
            .header("x-github-event", "push")
            .header("x-github-delivery", format!("pad-{n}"))
            .header("x-hub-signature-256", s)
            .header("content-type", "application/json")
            .body(body)
            .await;
        let key = r.json().as_object().and_then(|o| o.keys().next().cloned()).unwrap_or_default();
        *outcomes.entry(format!("{} {key}", r.status().as_u16())).or_default() += 1;
    }
    assert!(outcomes.contains_key("202 deferred"), "{outcomes:?}");
    assert!(outcomes.contains_key("202 dropped"), "{outcomes:?}");
    let kept: Option<i64> =
        db::query!("SELECT COALESCE(SUM(bytes), 0)::BIGINT FROM deferred_webhooks").scalar().await?;
    assert!(kept.unwrap_or(0) <= 1024 * 1024, "{kept:?} bytes kept for one installation");
    Ok(())
}

/// The ten-minute check redelivers a claimed installation's failed delivery once, and leaves alone an unclaimed one's,
/// one that succeeded on a later attempt, and one older than its window.
#[laravel::test(app = limited)]
async fn failed_deliveries_of_claimed_installations_are_redelivered_once(_app: Application) -> laravel::Result<()> {
    claimed_installation().await?;
    let now = laravel::now().timestamp();
    let at = |minutes: i64| {
        laravel::time::Timestamp::from_second(now.as_second() - minutes * 60).expect("a time").to_string()
    };
    let page_one = json!([
        { "id": 11, "guid": "claimed-failed", "delivered_at": at(5), "status_code": 503, "installation_id": 7, "event": "workflow_run" },
        { "id": 12, "guid": "unclaimed-failed", "delivered_at": at(6), "status_code": 0, "installation_id": 999, "event": "push" },
        { "id": 13, "guid": "retried-ok", "delivered_at": at(7), "status_code": 200, "installation_id": 7, "event": "push" },
    ]);
    let page_two = json!([
        { "id": 9, "guid": "retried-ok", "delivered_at": at(9), "status_code": 502, "installation_id": 7, "event": "push" },
        { "id": 8, "guid": "too-old", "delivered_at": at(60 * 30), "status_code": 500, "installation_id": 7, "event": "push" },
    ]);
    let github = client::fake()
        .with("api.github.com/app/hook/deliveries/*/attempts", client::response().status(202).json(json!({})))
        .with("api.github.com/app/hook/deliveries*", move |r: &client::Request| {
            if r.url().contains("cursor=two") {
                client::response().json(page_two.clone())
            } else {
                client::response()
                    .header(
                        "link",
                        "<https://api.github.com/app/hook/deliveries?per_page=100&cursor=two>; rel=\"next\"",
                    )
                    .json(page_one.clone())
            }
        });
    let first = app::forge::deliveries::redeliver_failed(&github_app()).await?;
    assert_eq!(first.redelivered, 1, "{first:?}");
    let posted: Vec<String> =
        github.sent().iter().filter(|r| r.url().ends_with("/attempts")).map(|r| r.url().to_string()).collect();
    assert_eq!(posted, vec!["https://api.github.com/app/hook/deliveries/11/attempts".to_string()]);
    // Again: already redelivered, so not again
    let second = app::forge::deliveries::redeliver_failed(&github_app()).await?;
    assert_eq!(second.redelivered, 0, "{second:?}");
    assert_eq!(github.sent().iter().filter(|r| r.url().ends_with("/attempts")).count(), 1);
    Ok(())
}

/// The same delivery twice from an unclaimed installation that lists a repository a project already links (installed
/// again on a new account) still attaches it: the onboarding path is unchanged.
#[laravel::test(app = limited)]
async fn an_unclaimed_installation_still_attaches_projects_that_link_its_repositories(
    app: Application,
) -> laravel::Result<()> {
    let project = claimed_installation().await?;
    db::query!("UPDATE projects SET forge_installation = NULL WHERE id = {project}").update().await?;
    let jobs = laravel::queue::fake();
    let _github = client::fake().with("api.github.com/app/installations/8", json!({ "id": 8 }));
    let account = json!({ "id": 5005, "login": "acme", "type": "Organization" });
    let created = json!({ "action": "created", "installation": { "id": 8, "account": account },
                          "repositories": [{ "id": 42, "full_name": "acme/web" }] });
    deliver(&app, "installation", &created).await.assert_ok().assert_json_path("linked", 1);
    let installation: Option<Option<String>> =
        db::query!("SELECT forge_installation FROM projects WHERE id = {project}").scalar().await?;
    assert_eq!(installation.flatten().as_deref(), Some("8"));
    jobs.assert_pushed_times::<RecheckAccess>(1);
    Ok(())
}

/// Anonymous OAuth client registrations: a few an hour from one address, a few a day in total.
#[laravel::test(app = limited)]
async fn oauth_registrations_are_limited_per_address_and_in_total(app: Application) -> laravel::Result<()> {
    let register = |address: &'static str| {
        app.post("/oauth/register").header("x-forwarded-for", address).json(json!({
            "client_name": "Flood", "redirect_uris": ["http://127.0.0.1:3000/callback"],
            "token_endpoint_auth_method": "none", "grant_types": ["authorization_code"], "response_types": ["code"],
        }))
    };
    let mut statuses = Vec::new();
    for _ in 0..4 {
        statuses.push(register("203.0.113.1").await.status().as_u16());
    }
    assert_eq!(statuses.iter().filter(|s| **s == 429).count(), 1, "the fourth from one address: {statuses:?}");
    assert!(statuses[..3].iter().all(|s| (200..300).contains(s)), "{statuses:?}");
    let r = register("203.0.113.1").await;
    r.assert_status(429);
    assert!(r.header("retry-after").is_some());
    let clients_before = count("oauth_clients").await?;
    for _ in 0..5 {
        register("203.0.113.2").await;
    }
    assert!(count("oauth_clients").await? - clients_before <= 2, "5 a day in total");
    Ok(())
}
