//! The GitHub App is public, so anyone can install it and make GitHub send its webhook (sc-9144). A flood from
//! installations nobody has claimed stays cheap and bounded: bad signatures are refused before anything is read or
//! written, each unclaimed installation and all of them together are limited, their deliveries queue no jobs, write
//! nothing but their own installation's row, and make no GitHub calls; and a claimed installation's delivery is still
//! acted on. Anonymous OAuth client registrations are limited too.

use crate::github_key::app_key;
use app::forge::events::PullRequestMerged;
use app::forge::webhooks::RecheckAccess;
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::{Digest, Sha256};

const SECRET: &str = "github-webhook-test";

/// Per minute: one unclaimed installation, all unclaimed together, one claimed installation, everything.
const PER_UNCLAIMED: u32 = 3;
const UNCLAIMED_TOTAL: u32 = 30;
const PER_INSTALLATION: u32 = 200;
const TOTAL: u32 = 2000;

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
        ])
        .create()
}

fn signature(body: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

/// One of GitHub's hook addresses ([`from_github`]).
const GITHUB_HOOK: [u8; 4] = [140, 82, 112, 1];
/// The range [`GITHUB_HOOK`] is in, cached as GitHub's hook addresses.
const GITHUB_HOOKS: &str = "140.82.112.0/20";

/// GitHub's hook addresses known, so deliveries from [`GITHUB_HOOK`] are read within GitHub's budget, as production
/// reads GitHub's (the list counts as stale, with no time it was read: nothing is refused). From anywhere else, every test's deliveries in the binary would be one sender's, sharing its 2 MB of the
/// outside budget: past two bodies at once the rest got "503 busy", failing whichever tests ran together (#768's CI,
/// 11 Dec 2026).
async fn from_github() -> laravel::Result<()> {
    use laravel::time::ToSpan;
    laravel::cache::put("github:hook-addresses", vec![GITHUB_HOOKS.to_string()], 1.hours()).await
}

/// The cache key of a rate limit's count for `key`, as `laravel::rate_limit` names it (before the cache's prefix): the
/// key's hash, so a bound on the limits' rows can't match them by name.
fn bucket(key: &str) -> String {
    format!("rate_limit:{}", hex::encode(&Sha256::digest(key.as_bytes())[..16]))
}

async fn send(app: &Application, kind: &str, body: String, signature: Option<String>) -> TestResponse {
    from_github().await.expect("GitHub's hook addresses cached");
    let mut request = app
        .post("/webhooks/github")
        .with_ip(GITHUB_HOOK)
        .header("x-github-event", kind)
        .header("x-github-delivery", laravel::str::uuid7().to_string())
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
    // A paying customer's installation (set up for its organization): its own limits, and nothing shared
    db::query!("UPDATE organizations SET plan = 'team' WHERE id = {org_id}").update().await?;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id) \
         VALUES ('7', '5005', 'acme', 'Organization', {org_id})"
    )
    .insert()
    .await?;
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
    // The limits' own rows: one per installation and the two shared counts, none for forged deliveries' installations,
    // and no other count
    let ours: Vec<String> = ["webhooks:github".to_string(), "webhooks:github:unclaimed".to_string()]
        .into_iter()
        .chain((0..N).map(|n| format!("webhooks:github:{}", 1000 + n)))
        .map(|key| bucket(&key))
        .collect();
    let forged: Vec<String> = (0..N).map(|n| bucket(&format!("webhooks:github:{}", 900 + n))).collect();
    let held: Vec<String> = db::query!("SELECT key FROM cache WHERE key LIKE '%rate_limit:%'")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("key"))
        .collect::<Result<_, _>>()?;
    // The store adds the cache's prefix
    let rows = |keys: &[String]| keys.iter().filter(|k| held.iter().any(|h| h.ends_with(k.as_str()))).count();
    assert_eq!(rows(&ours), N + 2, "a count for each installation and the two shared ones");
    assert_eq!(rows(&forged), 0, "no count for a forged delivery's installation");
    assert_eq!(held.len(), N + 2, "no other count");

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
    // The drain runs when the test says: unfaked, each kept delivery's request runs one inline, acting on kept
    // deliveries and taking the installation's count between the test's own steps (#768's CI, 11 Dec 2026)
    let jobs = laravel::queue::fake();
    let push = json!({ "ref": "refs/heads/main", "installation": { "id": 7 }, "repository": { "id": 42, "full_name": "acme/web" } });
    let mut statuses = std::collections::BTreeMap::<u16, u32>::new();
    // The count refills while the deliveries go in (a slow machine sends fewer a second), so send until one is kept,
    // then a few more
    for _ in 0..(PER_INSTALLATION * 3) {
        *statuses.entry(deliver(&app, "push", &push).await.status().as_u16()).or_default() += 1;
        if statuses.get(&202).copied().unwrap_or(0) >= 3 {
            break;
        }
    }
    assert!(statuses.get(&200).copied().unwrap_or(0) >= PER_INSTALLATION, "{statuses:?}");
    assert!(statuses.get(&202).copied().unwrap_or(0) >= 3, "{statuses:?}");
    assert_eq!(statuses.get(&429), None, "never refused: GitHub wouldn't redeliver it");
    let drains = jobs.pushed::<app::forge::deliveries::DrainDeferredWebhooks>().len();
    let run = json!({
        "action": "completed", "installation": { "id": 7 }, "repository": { "id": 42, "full_name": "acme/web" },
        "workflow_run": { "head_sha": "abc123", "conclusion": "failure",
          "html_url": "https://github.com/acme/web/actions/runs/9" },
    });
    let body = run.to_string();
    from_github().await?;
    let s = signature(&body);
    let r = app
        .post("/webhooks/github")
        .with_ip(GITHUB_HOOK)
        .header("x-github-event", "workflow_run")
        .header("x-github-delivery", "run-9")
        .header("x-hub-signature-256", s)
        .header("content-type", "application/json")
        .body(body)
        .await;
    r.assert_status(202).assert_json_path("deferred", "kept, and acted on shortly in the order it came");
    // Kept behind the installation's waiting deliveries, and a drain queued for it
    jobs.assert_pushed_times::<app::forge::deliveries::DrainDeferredWebhooks>(drains + 1);
    assert_eq!(app::models::Build::find_or_fail(build).await?.state, "receiving", "not yet");
    let kept: Option<i64> =
        db::query!("SELECT COUNT(*) FROM deferred_webhooks WHERE installation_id = '7'").scalar().await?;
    assert!(kept.unwrap_or(0) >= 2, "{kept:?}");
    let status = app.get("/status").await.json().clone();
    assert!(status["oldest_deferred_webhook_seconds"].as_i64().is_some(), "{status}");

    // Still over the limit, the drain acts on no more than the count has refilled since: a slow machine refills a few
    // a second (3 at 200 a minute), so one that stalled for a second or two may act on every kept delivery
    let first = app::forge::deliveries::drain(&github_app(), &limits()).await?;
    let all = i64::try_from(first.processed).unwrap_or(i64::MAX) >= kept.unwrap_or(0);
    assert!(first.blocked >= 1 || all, "{first:?} of {kept:?}");
    // The limit allows more again: they're acted on, the failed run's build closed
    laravel::rate_limit::clear("webhooks:github:7").await?;
    let drained = app::forge::deliveries::drain(&github_app(), &limits()).await?;
    assert!(first.processed + drained.processed >= 2, "{first:?} {drained:?}");
    assert_eq!(app::models::Build::find_or_fail(build).await?.state, "failed");
    events.assert_dispatched_where::<app::events::BuildChanged>(|e| e.build_id == build);
    let left: Option<String> = db::query!(
        "SELECT COALESCE(string_agg(format('%s attempts=%s claimed_until=%s seen=%s', d.kind, d.attempts, \
           d.claimed_until, s.state), '; '), '') \
         FROM deferred_webhooks d LEFT JOIN webhook_deliveries_seen s ON s.delivery = d.delivery"
    )
    .scalar()
    .await?;
    assert_eq!(left.as_deref(), Some(""), "every kept delivery acted on: {first:?} {drained:?}");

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

/// What's kept for later is capped per installation and in total: past a cap a claimed delivery is refused with a 503
/// (GitHub logs it as failed, so the redelivery check sends it again), never answered 202 and lost, and the store stays
/// within the cap.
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
        from_github().await?;
        let s = signature(&body);
        let r = app
            .post("/webhooks/github")
            .with_ip(GITHUB_HOOK)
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
    assert!(outcomes.contains_key("503 refused"), "{outcomes:?}");
    assert!(!outcomes.keys().any(|k| k.contains("dropped")), "{outcomes:?}");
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
    let first = app::forge::deliveries::redeliver_failed(&github_app(), 10).await?;
    assert_eq!(first.redelivered, 1, "{first:?}");
    assert!(!first.partial, "read back to the window's start");
    let pages = |g: &client::HttpFake| g.sent().iter().filter(|r| !r.url().ends_with("/attempts")).count();
    assert_eq!(pages(&github), 2);
    let posted: Vec<String> =
        github.sent().iter().filter(|r| r.url().ends_with("/attempts")).map(|r| r.url().to_string()).collect();
    assert_eq!(posted, vec!["https://api.github.com/app/hook/deliveries/11/attempts".to_string()]);
    // Again: the newest page reaches the last run's mark at once, so it reads one page and redelivers nothing
    let second = app::forge::deliveries::redeliver_failed(&github_app(), 10).await?;
    assert_eq!(second.redelivered, 0, "{second:?}");
    assert_eq!((second.read, second.partial), (0, false), "{second:?}");
    assert_eq!(pages(&github), 3, "one page, back to the mark");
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

fn register(app: &Application, path: &str) -> laravel::testing::TestRequest {
    app.post(path).json(json!({
        "client_name": "Flood", "redirect_uris": ["http://127.0.0.1:3000/callback"],
        "token_endpoint_auth_method": "none", "grant_types": ["authorization_code"], "response_types": ["code"],
    }))
}

/// Anonymous OAuth client registrations: a few an hour from one address, with or without a trailing slash.
#[laravel::test(app = limited)]
async fn oauth_registrations_are_limited_per_address_with_or_without_a_trailing_slash(
    app: Application,
) -> laravel::Result<()> {
    let mut statuses = Vec::new();
    for path in ["/oauth/register", "/oauth/register/", "/oauth/register", "/oauth/register/", "/OAUTH/register//"] {
        statuses.push(register(&app, path).await.status().as_u16());
    }
    let created = statuses.iter().filter(|s| (200..300).contains(*s)).count();
    assert!(created <= 3, "3 a day from one address, whatever the path's spelling: {statuses:?}");
    assert!(statuses.contains(&429), "{statuses:?}");
    let r = register(&app, "/oauth/register/").await;
    assert!(!r.status().is_success(), "{}", r.status());
    assert!(app::http::hosts::serves(app::http::hosts::Host::Mcp, "/oauth/register/"));
    assert!(!app::http::hosts::serves(app::http::hosts::Host::App, "/oauth/register/"));
    // An IPv6 host counts by its /64
    let a: std::net::IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
    let b: std::net::IpAddr = "2001:db8:1:2:bbbb::2".parse().unwrap();
    let (a, b) = (app::auth::oauth::registration_addresses(a), app::auth::oauth::registration_addresses(b));
    assert_eq!(a, b);
    assert_eq!(a, vec!["2001:db8:1:2::/64".to_string(), "2001:db8:1::/48".to_string()]);
    assert_eq!(
        app::auth::oauth::registration_addresses("203.0.113.9".parse().unwrap()),
        vec!["203.0.113.9".to_string()]
    );
    Ok(())
}

fn few_unused_clients() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_OAUTH_REGISTRATIONS_PER_ADDRESS", "100"),
            ("VISUALCI_OAUTH_UNUSED_CLIENTS", "3"),
            ("VISUALCI_OAUTH_UNUSED_CLIENTS_CEILING", "1000"),
        ])
        .create()
}

/// Clients that never connect are capped: a registration past the cap deletes the oldest unused one older than a day,
/// and is refused while every unused one is newer than that (a 2-hour-old one stays).
#[laravel::test(app = few_unused_clients)]
async fn unused_oauth_clients_are_capped_by_deleting_the_oldest(app: Application) -> laravel::Result<()> {
    for _ in 0..3 {
        assert!(register(&app, "/oauth/register").await.status().is_success());
    }
    register(&app, "/oauth/register").await.assert_status(429);
    assert_eq!(count("oauth_clients").await?, 3);
    let oldest: Option<String> =
        db::query!("SELECT client_key FROM oauth_clients ORDER BY created_at LIMIT 1").scalar().await?;
    let oldest = oldest.unwrap();
    // Two hours old: someone may still be signing up or installing the App, so it stays, and the registration waits
    db::query!("UPDATE oauth_clients SET created_at = created_at - 7200000000 WHERE client_key = {oldest}")
        .update()
        .await?;
    register(&app, "/oauth/register").await.assert_status(429);
    assert_eq!(count("oauth_clients").await?, 3);
    // Over a day old: it makes room
    db::query!("UPDATE oauth_clients SET created_at = created_at - 86400000000 WHERE client_key = {oldest}")
        .update()
        .await?;
    assert!(register(&app, "/oauth/register").await.status().is_success());
    assert_eq!(count("oauth_clients").await?, 3);
    let gone: Option<bool> =
        db::query!("SELECT NOT EXISTS (SELECT 1 FROM oauth_clients WHERE client_key = {oldest})").scalar().await?;
    assert_eq!(gone, Some(true), "the oldest unused client made room");
    Ok(())
}

/// Counts that can't be read never let a delivery through: claimed ones are kept for later, unclaimed ones dropped.
#[test]
fn uncounted_deliveries_are_never_accepted() {
    use app::forge::webhooks::{Admission, Claim, when_uncounted};
    for claim in [Claim::Unclaimed, Claim::Free, Claim::Paid] {
        assert_eq!(when_uncounted(claim), Admission::Over, "{claim:?}");
    }
}

fn free_with_a_small_total() -> Application {
    app::testing::configure()
        .with_envs([("VISUALCI_GITHUB_WEBHOOKS_PER_FREE_INSTALLATION", "2"), ("VISUALCI_GITHUB_WEBHOOKS_TOTAL", "1")])
        .create()
}

/// A free installation's delivery its own count allows but the shared one refuses gets its own count back, so the
/// refusal costs it nothing; a paid installation counts against nothing shared.
#[laravel::test(app = free_with_a_small_total)]
async fn a_refused_delivery_gives_its_counts_back(_app: Application) -> laravel::Result<()> {
    use app::forge::webhooks::{Admission, Claim, admit};
    let limits = limits();
    assert_eq!(admit(&limits, "push", Some("7"), Claim::Free).await, Admission::Accepted);
    // The shared count is used up: refused, and installation 7's second count given back
    assert_eq!(admit(&limits, "push", Some("7"), Claim::Free).await, Admission::Over);
    laravel::rate_limit::clear("webhooks:github").await?;
    assert_eq!(admit(&limits, "push", Some("7"), Claim::Free).await, Admission::Accepted, "its count was given back");
    // Paid: the shared count doesn't apply
    assert_eq!(admit(&limits, "push", Some("8"), Claim::Paid).await, Admission::Accepted);
    assert_eq!(admit(&limits, "push", Some("8"), Claim::Paid).await, Admission::Accepted);
    Ok(())
}

fn one_a_minute() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITHUB_WEBHOOK_SECRET", SECRET.to_string()),
            ("VISUALCI_GITHUB_APP_ID", "1".to_string()),
            ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key().to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_PER_INSTALLATION", "1".to_string()),
        ])
        .create()
}

fn pull_request(action: &str) -> serde_json::Value {
    json!({ "action": action, "installation": { "id": 7 }, "repository": { "id": 42, "full_name": "acme/web" },
            "pull_request": { "merged": false, "head": { "ref": "feature", "repo": { "full_name": "acme/web" } } } })
}

/// While an installation has deliveries kept for later, its new ones are kept behind them, even when its limit allows
/// them again: a pull request closed (kept) and then reopened is acted on in that order. Two drains at once act on
/// each delivery once.
#[laravel::test(app = one_a_minute)]
async fn kept_deliveries_are_acted_on_in_order_and_once(app: Application) -> laravel::Result<()> {
    use app::forge::events::{BranchClosed, BranchReopened};
    claimed_installation().await?;
    let events = laravel::event::fake();
    // The drain runs when the test says, not inline as tests' queue would run it
    let _jobs = laravel::queue::fake();
    let push = json!({ "ref": "refs/heads/main", "installation": { "id": 7 }, "repository": { "id": 42, "full_name": "acme/web" } });
    deliver(&app, "push", &push).await.assert_ok();
    deliver(&app, "pull_request", &pull_request("closed")).await.assert_status(202);
    laravel::rate_limit::clear("webhooks:github:7").await?;
    // Its limit allows one now, but the closed one is waiting: the reopened one waits behind it
    deliver(&app, "pull_request", &pull_request("reopened")).await.assert_status(202);
    events.assert_not_dispatched::<BranchClosed>();
    events.assert_not_dispatched::<BranchReopened>();
    let kinds: Vec<String> = db::query!("SELECT payload::jsonb->>'action' AS a FROM deferred_webhooks ORDER BY id")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("a"))
        .collect::<Result<_, _>>()?;
    assert_eq!(kinds, vec!["closed".to_string(), "reopened".to_string()]);

    laravel::rate_limit::clear("webhooks:github:7").await?;
    let unlimited = app::config::Limits { webhooks_per_installation: 1000, ..limits() };
    let github = github_app();
    let (a, b) = tokio::join!(
        app::forge::deliveries::drain(&github, &unlimited),
        app::forge::deliveries::drain(&github, &unlimited)
    );
    let (a, b) = (a?, b?);
    assert_eq!(a.processed + b.processed, 2, "{a:?} {b:?}");
    events.assert_dispatched_times::<BranchClosed>(1);
    events.assert_dispatched_times::<BranchReopened>(1);
    assert_eq!(count_deferred().await?, 0);
    Ok(())
}

async fn count_deferred() -> laravel::Result<i64> {
    Ok(db::query!("SELECT COUNT(*) FROM deferred_webhooks").scalar::<i64>().await?.unwrap_or(0))
}

/// A claimed installation's delivery sent twice (GitHub redelivering one that ran past its 10-second wait) is acted on
/// once.
#[laravel::test(app = limited)]
async fn a_delivery_sent_twice_is_acted_on_once(app: Application) -> laravel::Result<()> {
    use app::forge::events::BranchClosed;
    claimed_installation().await?;
    let events = laravel::event::fake();
    let body = pull_request("closed").to_string();
    from_github().await?;
    let s = signature(&body);
    let send_it = || {
        app.post("/webhooks/github")
            .with_ip(GITHUB_HOOK)
            .header("x-github-event", "pull_request")
            .header("x-github-delivery", "same-guid")
            .header("x-hub-signature-256", s.clone())
            .header("content-type", "application/json")
            .body(body.clone())
    };
    send_it().await.assert_ok().assert_json_path("dispatched", 1);
    send_it().await.assert_ok().assert_json_path("duplicate", "acted on already");
    events.assert_dispatched_times::<BranchClosed>(1);
    Ok(())
}

/// A redelivery GitHub refuses is recorded and the run goes on to the next; it's asked for again once its backoff has
/// passed.
#[laravel::test(app = limited)]
async fn a_refused_redelivery_is_recorded_and_the_run_goes_on(_app: Application) -> laravel::Result<()> {
    use app::forge::deliveries::redeliver_failed;
    claimed_installation().await?;
    let at = laravel::time::Timestamp::from_second(laravel::now().timestamp().as_second() - 60).unwrap().to_string();
    let log = json!([
        { "id": 22, "guid": "second", "delivered_at": at, "status_code": 500, "installation_id": 7 },
        { "id": 21, "guid": "first", "delivered_at": at, "status_code": 500, "installation_id": 7 },
    ]);
    let refuse = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let refusing = refuse.clone();
    let github = client::fake()
        .with("api.github.com/app/hook/deliveries/21/attempts", move |_: &client::Request| {
            if refusing.load(std::sync::atomic::Ordering::SeqCst) { 500 } else { 202 }
        })
        .with("api.github.com/app/hook/deliveries/*/attempts", 202)
        .with("api.github.com/app/hook/deliveries*", client::response().json(log));
    let run = redeliver_failed(&github_app(), 10).await?;
    assert_eq!((run.redelivered, run.refused), (1, 1), "{run:?}");
    let error: Option<Option<String>> =
        db::query!("SELECT error FROM webhook_redeliveries WHERE guid = 'first'").scalar().await?;
    assert!(error.flatten().is_some_and(|e| e.contains("500")));
    // Backing off: not asked again yet
    refuse.store(false, std::sync::atomic::Ordering::SeqCst);
    let run = redeliver_failed(&github_app(), 10).await?;
    assert_eq!((run.redelivered, run.waiting), (0, 0), "{run:?}");
    db::query!("UPDATE webhook_redeliveries SET next_at = now() WHERE guid = 'first'").update().await?;
    let run = redeliver_failed(&github_app(), 10).await?;
    assert_eq!(run.redelivered, 1, "{run:?}");
    // Refused with a 500 on all three tries of the first run (a 5xx is tried again, after 1 s and then 2 s; the fake doesn't wait), then taken
    assert_eq!(github.sent().iter().filter(|r| r.url().ends_with("/21/attempts")).count(), 4);
    assert_eq!(github.sent().iter().filter(|r| r.url().ends_with("/22/attempts")).count(), 1);
    Ok(())
}

fn minutes_ago(minutes: i64) -> String {
    laravel::time::Timestamp::from_second(laravel::now().timestamp().as_second() - minutes * 60).unwrap().to_string()
}

/// A 15-minute outage failed 40 of one customer's deliveries: all 40 are redelivered over the next runs (10 a run for
/// one installation), none skipped because the log's mark moved past them.
#[laravel::test(app = limited)]
async fn every_failed_delivery_is_redelivered_over_several_runs(_app: Application) -> laravel::Result<()> {
    use app::forge::deliveries::{REDELIVERIES_PER_INSTALLATION, redeliver_failed};
    claimed_installation().await?;
    let log: Vec<serde_json::Value> = (1..=40)
        .rev()
        .map(|n| {
            json!({ "id": 100 + n, "guid": format!("outage-{n}"), "delivered_at": minutes_ago(20 - n / 3),
                         "status_code": 503, "installation_id": 7 })
        })
        .collect();
    let github = client::fake()
        .with("api.github.com/app/hook/deliveries/*/attempts", 202)
        .with("api.github.com/app/hook/deliveries*", client::response().json(serde_json::Value::Array(log)));
    let mut redelivered = 0;
    for run in 1..=4 {
        let r = redeliver_failed(&github_app(), 10).await?;
        assert_eq!(r.redelivered, REDELIVERIES_PER_INSTALLATION, "run {run}: {r:?}");
        redelivered += r.redelivered;
    }
    assert_eq!(redelivered, 40);
    let asked: std::collections::HashSet<String> =
        github.sent().iter().filter(|r| r.url().ends_with("/attempts")).map(|r| r.url().to_string()).collect();
    assert_eq!(asked.len(), 40, "each once");
    let fifth = redeliver_failed(&github_app(), 10).await?;
    assert_eq!(fifth.redelivered, 0, "{fifth:?}");
    Ok(())
}

/// A run that stops at its page cap goes on from where it stopped next time, and the mark moves only once the scan has
/// read everything back to the old one: failures on every page are found.
#[laravel::test(app = limited)]
async fn a_partial_run_goes_on_from_its_cursor(_app: Application) -> laravel::Result<()> {
    use app::forge::deliveries::{health, redeliver_failed};
    claimed_installation().await?;
    let page = |n: i64| {
        json!([{ "id": 300 - n, "guid": format!("page-{n}"), "delivered_at": minutes_ago(n), "status_code": 500,
                 "installation_id": 7 }])
    };
    let github = client::fake().with("api.github.com/app/hook/deliveries/*/attempts", 202).with(
        "api.github.com/app/hook/deliveries*",
        move |r: &client::Request| {
            let n: i64 = r
                .url()
                .split("cursor=")
                .nth(1)
                .and_then(|c| c.split('&').next())
                .and_then(|c| c.parse().ok())
                .unwrap_or(1);
            let mut response = client::response().json(page(n));
            if n < 3 {
                response = response.header(
                    "link",
                    &format!(
                        "<https://api.github.com/app/hook/deliveries?per_page=100&cursor={}>; rel=\"next\"",
                        n + 1
                    ),
                );
            }
            response
        },
    );
    let first = redeliver_failed(&github_app(), 1).await?;
    assert!(first.partial && health(&first).is_err(), "{first:?}");
    let second = redeliver_failed(&github_app(), 1).await?;
    assert!(second.partial, "{second:?}");
    let third = redeliver_failed(&github_app(), 1).await?;
    assert!(!third.partial && health(&third).is_ok(), "{third:?}");
    let listed: Vec<String> =
        github.sent().iter().filter(|r| !r.url().ends_with("/attempts")).map(|r| r.url().to_string()).collect();
    assert_eq!(listed.len(), 3, "each page once: {listed:?}");
    assert!(listed[1].contains("cursor=2") && listed[2].contains("cursor=3"), "{listed:?}");
    let found: Option<i64> = db::query!("SELECT COUNT(*) FROM webhook_redeliveries").scalar().await?;
    assert_eq!(found, Some(3), "a failure from every page");
    let mark: Option<Option<i64>> =
        db::query!("SELECT delivery_id FROM webhook_redelivery_marks WHERE name = 'github'").scalar().await?;
    assert_eq!(mark.flatten(), Some(299), "the newest the scan started from");
    Ok(())
}

/// A delivery that was redelivered but whose new attempt failed too is asked for again after a backoff, and given up
/// after `REDELIVERY_TRIES`.
#[laravel::test(app = limited)]
async fn a_redelivery_that_fails_again_is_retried_then_given_up(_app: Application) -> laravel::Result<()> {
    use app::forge::deliveries::{REDELIVERY_TRIES, redeliver_failed};
    claimed_installation().await?;
    let log = std::sync::Arc::new(std::sync::Mutex::new(vec![
        json!({ "id": 11, "guid": "again", "delivered_at": minutes_ago(5), "status_code": 503, "installation_id": 7 }),
    ]));
    let served = log.clone();
    let _github = client::fake()
        .with("api.github.com/app/hook/deliveries/*/attempts", 202)
        .with("api.github.com/app/hook/deliveries*", move |_: &client::Request| {
            client::response().json(serde_json::Value::Array(served.lock().unwrap().clone()))
        });
    assert_eq!(redeliver_failed(&github_app(), 10).await?.redelivered, 1);
    for attempt in 2..=REDELIVERY_TRIES {
        // Its redelivery failed too: a newer attempt in the log
        log.lock().unwrap().insert(
            0,
            json!({ "id": 100 + i64::from(attempt), "guid": "again", "delivered_at": minutes_ago(1),
                    "status_code": 503, "installation_id": 7, "redelivery": true }),
        );
        let r = redeliver_failed(&github_app(), 10).await?;
        assert_eq!(r.redelivered, 0, "backing off: {r:?}");
        let state: Option<String> =
            db::query!("SELECT state FROM webhook_redeliveries WHERE guid = 'again'").scalar().await?;
        assert_eq!(state.as_deref(), Some("pending"));
        db::query!("UPDATE webhook_redeliveries SET next_at = now() WHERE guid = 'again'").update().await?;
        assert_eq!(redeliver_failed(&github_app(), 10).await?.redelivered, 1, "attempt {attempt}");
    }
    log.lock().unwrap().insert(
        0,
        json!({ "id": 900, "guid": "again", "delivered_at": minutes_ago(0), "status_code": 503, "installation_id": 7 }),
    );
    let r = redeliver_failed(&github_app(), 10).await?;
    assert_eq!(r.given_up, 1, "{r:?}");
    let state: Option<String> =
        db::query!("SELECT state FROM webhook_redeliveries WHERE guid = 'again'").scalar().await?;
    assert_eq!(state.as_deref(), Some("given_up"));
    Ok(())
}

/// Deliveries kept for two installations at once both go in, and the byte counters match what's kept.
#[laravel::test(app = limited)]
async fn defers_for_different_installations_count_their_bytes(_app: Application) -> laravel::Result<()> {
    use app::forge::deliveries::defer;
    use app::forge::webhooks::Claim;
    let _jobs = laravel::queue::fake();
    let limits = limits();
    let (a, b) = tokio::join!(
        defer(&limits, Claim::Paid, "71", "g-71", "push", b"{\"n\":71}"),
        defer(&limits, Claim::Free, "72", "g-72", "push", b"{\"n\":7200}")
    );
    assert_eq!((a?.0, b?.0), (202, 202));
    let rows = db::query!("SELECT scope, bytes FROM deferred_webhook_bytes ORDER BY scope").select().await?;
    let counted: Vec<(String, i64)> =
        rows.iter().map(|r| Ok((r.try_get("scope")?, r.try_get("bytes")?))).collect::<laravel::Result<_>>()?;
    assert_eq!(
        counted,
        vec![("free".into(), 10), ("installation:71".into(), 8), ("installation:72".into(), 10), ("total".into(), 18)]
    );
    Ok(())
}

/// A kept delivery is counted as an attempt when a drain takes it, so one that kills the worker each time is dropped
/// after its attempts instead of holding its installation for good.
#[laravel::test(app = limited)]
async fn a_delivery_that_keeps_killing_the_drain_is_dropped(_app: Application) -> laravel::Result<()> {
    claimed_installation().await?;
    let events = laravel::event::fake();
    let payload = pull_request("closed").to_string();
    // Taken five times by drains that never came back
    db::query!(
        "INSERT INTO deferred_webhooks (installation_id, delivery, kind, payload, bytes, paid, attempts) \
         VALUES ('7', 'killer', 'pull_request', {payload}, 10, true, 5)"
    )
    .insert()
    .await?;
    let drained = app::forge::deliveries::drain(&github_app(), &limits()).await?;
    assert_eq!((drained.processed, drained.failed), (0, 1), "{drained:?}");
    events.assert_not_dispatched::<app::forge::events::BranchClosed>();
    assert_eq!(count_deferred().await?, 0);
    Ok(())
}

/// Only the organization an installation is set up for decides its plan: a paid organization's project linked through
/// someone else's free installation doesn't make it paid.
#[laravel::test(app = limited)]
async fn only_the_organization_set_up_decides_the_plan(_app: Application) -> laravel::Result<()> {
    use app::forge::webhooks::{Claim, claim};
    let project = claimed_installation().await?;
    assert_eq!(claim("7").await?, Claim::Paid);
    let free = app::testing::fixtures::organization("someone").await?;
    let free_id = free.id;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id) \
         VALUES ('9', '6006', 'someone', 'Organization', {free_id})"
    )
    .insert()
    .await?;
    db::query!("UPDATE projects SET forge_installation = '9' WHERE id = {project}").update().await?;
    assert_eq!(claim("9").await?, Claim::Free, "the paid organization's project linked through it doesn't lift it");
    assert_eq!(claim("10").await?, Claim::Unclaimed);
    Ok(())
}

/// A claim left `processing` (its request cut off mid-way, its worker gone) is taken over by the next delivery of the
/// same GUID after the takeover time, and the delivery is acted on once; one being acted on right now gets a 409 (not a
/// 2xx, so GitHub's log keeps it for the redelivery check), never "duplicate".
#[laravel::test(app = limited)]
async fn an_abandoned_claim_is_taken_over_and_acted_on_once(app: Application) -> laravel::Result<()> {
    use app::forge::events::BranchClosed;
    claimed_installation().await?;
    let events = laravel::event::fake();
    db::query!(
        "INSERT INTO webhook_deliveries_seen (delivery, state, started_at) VALUES \
           ('abandoned', 'processing', now() - interval '3 minutes'), ('busy', 'processing', now())"
    )
    .insert()
    .await?;
    let body = pull_request("closed").to_string();
    from_github().await?;
    let s = signature(&body);
    let send_it = |guid: &'static str| {
        app.post("/webhooks/github")
            .with_ip(GITHUB_HOOK)
            .header("x-github-event", "pull_request")
            .header("x-github-delivery", guid)
            .header("x-hub-signature-256", s.clone())
            .header("content-type", "application/json")
            .body(body.clone())
    };
    send_it("busy").await.assert_status(409);
    events.assert_not_dispatched::<BranchClosed>();
    send_it("abandoned").await.assert_ok().assert_json_path("dispatched", 1);
    send_it("abandoned").await.assert_ok().assert_json_path("duplicate", "acted on already");
    events.assert_dispatched_times::<BranchClosed>(1);
    let state: Option<String> =
        db::query!("SELECT state FROM webhook_deliveries_seen WHERE delivery = 'abandoned'").scalar().await?;
    assert_eq!(state.as_deref(), Some("done"));
    Ok(())
}

/// Paid installations' failed deliveries are asked for first: 3,000 older ones of free installations don't hold up a
/// paid customer's. A free installation's 507 (its own store at its cap) isn't recorded at all.
#[laravel::test(app = limited)]
async fn a_paid_failure_is_redelivered_ahead_of_older_free_ones(_app: Application) -> laravel::Result<()> {
    use app::forge::deliveries::redeliver_failed;
    claimed_installation().await?;
    db::query!(
        "INSERT INTO webhook_redeliveries (guid, installation_id, paid, first_attempt_id, last_attempt_id) \
         SELECT 'free-' || n, (1000 + n / 100)::text, false, n, n FROM generate_series(1, 3000) n"
    )
    .insert()
    .await?;
    let log = json!([
        { "id": 9001, "guid": "paid-fail", "delivered_at": minutes_ago(1), "status_code": 503, "installation_id": 7 },
        { "id": 9000, "guid": "full-store", "delivered_at": minutes_ago(1), "status_code": 507, "installation_id": 7 },
    ]);
    let github = client::fake()
        .with("api.github.com/app/hook/deliveries/*/attempts", 202)
        .with("api.github.com/app/hook/deliveries*", client::response().json(log));
    redeliver_failed(&github_app(), 10).await?;
    assert!(
        github.sent().iter().any(|r| r.url().ends_with("/deliveries/9001/attempts")),
        "the paid failure was asked for in this run"
    );
    let full: Option<i64> =
        db::query!("SELECT COUNT(*) FROM webhook_redeliveries WHERE guid = 'full-store'").scalar().await?;
    assert_eq!(full, Some(0), "a 507 isn't recorded");
    Ok(())
}

/// One free installation can have at most 100 failed deliveries waiting; the rest are given up at once.
#[laravel::test(app = limited)]
async fn a_free_installation_has_at_most_a_hundred_waiting(_app: Application) -> laravel::Result<()> {
    use app::forge::deliveries::{PENDING_PER_FREE_INSTALLATION, redeliver_failed};
    let org = app::testing::fixtures::organization("freebie").await?;
    let org_id = org.id;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id) \
         VALUES ('55', '5555', 'freebie', 'Organization', {org_id})"
    )
    .insert()
    .await?;
    let log: Vec<serde_json::Value> = (1..=150)
        .rev()
        .map(|n| {
            json!({ "id": n, "guid": format!("f-{n}"), "delivered_at": minutes_ago(1), "status_code": 503,
                         "installation_id": 55 })
        })
        .collect();
    let _github = client::fake()
        .with("api.github.com/app/hook/deliveries/*/attempts", 202)
        .with("api.github.com/app/hook/deliveries*", client::response().json(serde_json::Value::Array(log)));
    redeliver_failed(&github_app(), 10).await?;
    let waiting: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM webhook_redeliveries WHERE installation_id = '55' AND state IN ('pending', 'redelivered')"
    )
    .scalar()
    .await?;
    assert_eq!(waiting, Some(PENDING_PER_FREE_INSTALLATION));
    Ok(())
}

/// A saved cursor GitHub no longer takes: the run starts again from the newest page.
#[laravel::test(app = limited)]
async fn a_rejected_resume_cursor_starts_again_from_the_top(_app: Application) -> laravel::Result<()> {
    use app::forge::deliveries::redeliver_failed;
    claimed_installation().await?;
    db::query!(
        "INSERT INTO webhook_redelivery_marks (name, delivery_id, resume_cursor, resume_newest) \
         VALUES ('github', 10, 'expired', 50)"
    )
    .insert()
    .await?;
    let github = client::fake()
        .with("api.github.com/app/hook/deliveries/*/attempts", 202)
        .with("api.github.com/app/hook/deliveries*", |r: &client::Request| {
            if r.url().contains("cursor=expired") {
                client::response().status(422).json(json!({ "message": "invalid cursor" }))
            } else {
                client::response().json(json!([
                    { "id": 60, "guid": "late", "delivered_at": minutes_ago(1), "status_code": 500, "installation_id": 7 },
                ]))
            }
        });
    let run = redeliver_failed(&github_app(), 10).await?;
    assert!(!run.partial, "{run:?}");
    assert_eq!(run.redelivered, 1, "{run:?}");
    assert!(github.sent().iter().any(|r| r.url().ends_with("/deliveries/60/attempts")));
    let state =
        db::query!("SELECT delivery_id, resume_cursor FROM webhook_redelivery_marks").select_one().await?.unwrap();
    assert_eq!(state.try_get::<Option<i64>>("delivery_id")?, Some(60));
    assert_eq!(state.try_get::<Option<String>>("resume_cursor")?, None);
    Ok(())
}

fn register_for(app: &Application, redirect: &str) -> laravel::testing::TestRequest {
    app.post("/oauth/register").json(json!({
        "client_name": "Connector", "redirect_uris": [redirect],
        "token_endpoint_auth_method": "none", "grant_types": ["authorization_code"], "response_types": ["code"],
    }))
}

/// A known platform's callback host (claude.ai, whose users' connectors register from its shared addresses) gets far
/// more than the per-address limit from one address; made-up callback hosts from one address stop at the per-address
/// limit, and at the number of different hosts.
#[laravel::test]
async fn registrations_are_counted_per_address_and_redirect_host(app: Application) -> laravel::Result<()> {
    for n in 1..=80 {
        let r = register_for(&app, "https://claude.ai/api/mcp/auth_callback").await;
        assert!(r.status().is_success(), "claude.ai registration {n}: {}", r.status());
    }
    // Made-up hosts: 50 for one, then the address's 60 in all
    for n in 1..=50 {
        let r = register_for(&app, "https://made-up-1.example/cb").await;
        assert!(r.status().is_success(), "made-up host registration {n}: {}", r.status());
    }
    register_for(&app, "https://made-up-1.example/cb").await.assert_status(429);
    for n in 1..=10 {
        let r = register_for(&app, "https://made-up-2.example/cb").await;
        assert!(r.status().is_success(), "second host registration {n}: {}", r.status());
    }
    register_for(&app, "https://made-up-2.example/cb").await.assert_status(429);
    assert_eq!(app::auth::oauth::redirect_host(br#"{"redirect_uris":["https://Claude.AI/cb"]}"#), "claude.ai");
    assert_eq!(app::auth::oauth::redirect_host(b"not json"), "-");
    Ok(())
}

fn many_per_address() -> Application {
    app::testing::configure().with_envs([("VISUALCI_OAUTH_REGISTRATIONS_PER_ADDRESS", "1000")]).create()
}

/// One address registers clients for at most 3 different (non-platform) redirect hosts a day.
#[laravel::test(app = many_per_address)]
async fn an_address_registers_for_at_most_three_redirect_hosts(app: Application) -> laravel::Result<()> {
    for host in ["a.example", "b.example", "c.example"] {
        assert!(register_for(&app, &format!("https://{host}/cb")).await.status().is_success(), "{host}");
    }
    register_for(&app, "https://d.example/cb").await.assert_status(429);
    assert!(register_for(&app, "https://a.example/cb").await.status().is_success(), "a host it already uses");
    assert!(register_for(&app, "https://claude.ai/cb").await.status().is_success(), "a platform's host isn't counted");
    Ok(())
}

fn tight_ceiling() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_OAUTH_REGISTRATIONS_PER_ADDRESS", "100"),
            ("VISUALCI_OAUTH_UNUSED_CLIENTS", "2"),
            ("VISUALCI_OAUTH_UNUSED_CLIENTS_CEILING", "3"),
        ])
        .create()
}

/// Past the ceiling, the oldest unused clients are deleted whatever their age, so young registrations can't keep the
/// table full for good.
#[laravel::test(app = tight_ceiling)]
async fn past_the_ceiling_the_oldest_unused_clients_go_whatever_their_age(app: Application) -> laravel::Result<()> {
    let now = laravel::now().timestamp().as_second() * 1_000_000;
    for n in 0..5i64 {
        let (key, id, at) = (format!("young-{n}"), format!("young-{n}"), now - n * 1_000_000);
        db::query!(
            "INSERT INTO oauth_clients (client_key, client_id, registration, name, redirect_uris, created_at) \
             VALUES ({key}, {id}, 'dynamic', 'Young', '[]', {at})"
        )
        .insert()
        .await?;
    }
    // Five young clients, past the ceiling of 3: the three oldest go, then the cap of 2 has nothing old enough to free
    register(&app, "/oauth/register").await.assert_status(429);
    assert_eq!(count("oauth_clients").await?, 2);
    let left: Vec<String> = db::query!("SELECT client_key FROM oauth_clients ORDER BY client_key")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("client_key"))
        .collect::<Result<_, _>>()?;
    assert_eq!(left, vec!["young-0".to_string(), "young-1".to_string()], "the newest stay");
    Ok(())
}

#[test]
fn addresses_are_matched_against_cidr_ranges() {
    use app::forge::webhook_senders::in_range;
    assert!(in_range("192.30.252.10".parse().unwrap(), "192.30.252.0/22"));
    assert!(!in_range("192.30.0.1".parse().unwrap(), "192.30.252.0/22"));
    assert!(in_range("2a0a:a440::1".parse().unwrap(), "2a0a:a440::/29"));
    assert!(!in_range("2a0a:a440::1".parse().unwrap(), "192.30.252.0/22"));
    assert!(in_range("::ffff:192.30.252.10".parse().unwrap(), "192.30.252.0/22"));
}

/// A claim taken over by another delivery isn't undone by the first one's late release: only the claim's owner may
/// let it go or finish it.
#[laravel::test(app = limited)]
async fn a_late_release_does_not_undo_a_takeover(_app: Application) -> laravel::Result<()> {
    use app::forge::webhooks::{DeliveryClaim, claim_delivery, finish_delivery, release_delivery};
    db::query!(
        "INSERT INTO webhook_deliveries_seen (delivery, owner, started_at) \
         VALUES ('taken', 'first-owner', now() - interval '3 minutes')"
    )
    .insert()
    .await?;
    let DeliveryClaim::Claimed(second) = claim_delivery("taken").await? else { panic!("taken over") };
    assert_ne!(second, "first-owner");
    // The first one, back late, lets go and finishes: neither touches the takeover's claim
    release_delivery("taken", "first-owner").await?;
    finish_delivery("taken", "first-owner").await?;
    let row =
        db::query!("SELECT state, owner FROM webhook_deliveries_seen WHERE delivery = 'taken'").select_one().await?;
    let row = row.expect("still claimed");
    assert_eq!(row.try_get::<String>("state")?, "processing");
    assert_eq!(row.try_get::<String>("owner")?, second);
    assert_eq!(claim_delivery("taken").await?, DeliveryClaim::InProgress);
    finish_delivery("taken", &second).await?;
    assert_eq!(claim_delivery("taken").await?, DeliveryClaim::Done);
    Ok(())
}

fn free_tight_store() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITHUB_WEBHOOK_SECRET", SECRET.to_string()),
            ("VISUALCI_GITHUB_APP_ID", "1".to_string()),
            ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key().to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_PER_FREE_INSTALLATION", "1".to_string()),
            ("VISUALCI_GITHUB_WEBHOOKS_DEFERRED_PER_FREE_INSTALLATION_MB", "1".to_string()),
        ])
        .create()
}

/// An installation set up for a free organization keeps its free limits, but when a paid organization has a project
/// linked through it, its deliveries past the store's cap answer 503 (redelivered), not 507, and its failures are asked
/// for first, without the free queue cap.
#[laravel::test(app = free_tight_store)]
async fn a_free_installation_with_a_paid_project_linked_is_still_redelivered(app: Application) -> laravel::Result<()> {
    let project = claimed_installation().await?;
    let free = app::testing::fixtures::organization("freeorg").await?;
    let free_id = free.id;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id) \
         VALUES ('9', '6006', 'freeorg', 'Organization', {free_id})"
    )
    .insert()
    .await?;
    // acme (paid) links its project through installation 9, set up for the free organization
    db::query!("UPDATE projects SET forge_installation = '9' WHERE id = {project}").update().await?;
    assert_eq!(app::forge::webhooks::claim("9").await?, app::forge::webhooks::Claim::Free);
    let _events = laravel::event::fake();
    let pad = "x".repeat(300 * 1024);
    let mut statuses = std::collections::BTreeSet::new();
    for _ in 0..8 {
        let push = json!({ "ref": "refs/heads/main", "installation": { "id": 9 }, "pad": pad,
                           "repository": { "id": 42, "full_name": "acme/web" } });
        statuses.insert(deliver(&app, "push", &push).await.status().as_u16());
    }
    assert!(statuses.contains(&503), "{statuses:?}");
    assert!(!statuses.contains(&507), "{statuses:?}");

    // Its failed deliveries are marked to be asked for first, without the free queue cap
    let log: Vec<serde_json::Value> = (1..=120)
        .rev()
        .map(|n| {
            json!({ "id": n, "guid": format!("p-{n}"), "delivered_at": minutes_ago(1), "status_code": 503,
                         "installation_id": 9 })
        })
        .collect();
    let _github = client::fake()
        .with("api.github.com/app/hook/deliveries/*/attempts", 202)
        .with("api.github.com/app/hook/deliveries*", client::response().json(serde_json::Value::Array(log)));
    app::forge::deliveries::redeliver_failed(&github_app(), 10).await?;
    let row = db::query!(
        "SELECT COUNT(*) FILTER (WHERE paid) AS first, COUNT(*) FILTER (WHERE state = 'given_up') AS given_up \
         FROM webhook_redeliveries WHERE installation_id = '9'"
    )
    .select_one()
    .await?
    .expect("counts");
    assert_eq!(row.try_get::<i64>("first")?, 120);
    assert_eq!(row.try_get::<i64>("given_up")?, 0);
    Ok(())
}

fn claude_everywhere() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_OAUTH_PLATFORM_ADDRESSES", "claude.ai=0.0.0.0/0,::/0"),
            ("VISUALCI_OAUTH_REGISTRATIONS_PER_ADDRESS", "3"),
        ])
        .create()
}

/// From an address in the platform's egress ranges (here every address), a registration whose every redirect host is
/// claude.ai gets the platform's allowance; one mixing claude.ai with another host gets the ordinary limits.
#[laravel::test(app = claude_everywhere)]
async fn a_platform_host_from_its_ranges_gets_the_platform_allowance(app: Application) -> laravel::Result<()> {
    for n in 1..=20 {
        let r = register_for(&app, "https://claude.ai/api/mcp/auth_callback").await;
        assert!(r.status().is_success(), "verified claude.ai registration {n}: {}", r.status());
    }
    let mixed = |app: &Application| {
        app.post("/oauth/register").json(json!({
            "client_name": "Mixed", "redirect_uris": ["https://claude.ai/cb", "https://evil.example/cb"],
            "token_endpoint_auth_method": "none", "grant_types": ["authorization_code"], "response_types": ["code"],
        }))
    };
    for n in 1..=3 {
        assert!(mixed(&app).await.status().is_success(), "mixed registration {n}");
    }
    mixed(&app).await.assert_status(429);
    assert!(register_for(&app, "https://claude.ai/cb").await.status().is_success(), "the platform's own count");
    assert_eq!(
        app::auth::oauth::redirect_hosts(
            br#"{"redirect_uris":["https://claude.ai/a","https://Claude.ai/b","https://x.example/c"]}"#
        ),
        vec!["claude.ai".to_string(), "x.example".to_string()]
    );
    Ok(())
}

fn claude_elsewhere() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_OAUTH_PLATFORM_ADDRESSES", "claude.ai=203.0.113.0/24"),
            ("VISUALCI_OAUTH_PLATFORM_UNVERIFIED_PER_ADDRESS", "10"),
            ("VISUALCI_OAUTH_PLATFORM_UNVERIFIED_PER_DAY", "4"),
        ])
        .create()
}

/// From an address outside the platform's ranges, claude.ai registrations share one pool for every such address (and a
/// per-address share of it), never the platform's per-address allowance; refusals show on /status.
#[laravel::test(app = claude_elsewhere)]
async fn a_platform_host_from_elsewhere_shares_one_pool(app: Application) -> laravel::Result<()> {
    for n in 1..=4 {
        let r = register_for(&app, "https://claude.ai/api/mcp/auth_callback").await;
        assert!(r.status().is_success(), "unverified claude.ai registration {n}: {}", r.status());
    }
    register_for(&app, "https://claude.ai/api/mcp/auth_callback").await.assert_status(429);
    let status = app.get("/status").await.json().clone();
    assert_eq!(status["oauth_platform_unverified_used_today"]["claude.ai"], 4, "{status}");
    assert!(status["oauth_registrations_refused_last_hour"].as_i64().unwrap_or(0) >= 1, "{status}");
    // Ordinary hosts from the same address aren't held back by the platform's pool
    assert!(register_for(&app, "https://own.example/cb").await.status().is_success());
    Ok(())
}

/// OpenAI's published list is read into the cache store, and a failed read keeps the last good copy.
#[laravel::test(app = limited)]
async fn openais_published_ranges_are_read_and_kept(_app: Application) -> laravel::Result<()> {
    use app::auth::platforms::{OPENAI_CONNECTORS_URL, ranges, refresh_openai};
    let good = client::fake().with(
        OPENAI_CONNECTORS_URL,
        json!({ "creationTime": "2026-12-04", "prefixes": [{ "ipv4Prefix": "52.17.188.55/32" }, { "ipv4Prefix": "9.129.0.0/16" }] }),
    );
    assert_eq!(refresh_openai().await?, 2);
    drop(good);
    let limits = limits();
    assert!(app::auth::platforms::verified(&limits, "chatgpt.com", "9.129.1.2".parse().unwrap()).await);
    assert!(!app::auth::platforms::verified(&limits, "chatgpt.com", "8.8.8.8".parse().unwrap()).await);
    let broad = client::fake().with(
        OPENAI_CONNECTORS_URL,
        json!({ "prefixes": [{ "ipv4Prefix": "0.0.0.0/0" }, { "ipv4Prefix": "10.0.0.0/8" }] }),
    );
    assert!(refresh_openai().await.is_err(), "only too-broad prefixes: a failed read");
    drop(broad);
    assert!(!app::auth::platforms::verified(&limits, "chatgpt.com", "8.8.8.8".parse().unwrap()).await);
    assert_eq!(ranges(&limits, "chatgpt.com").await.len(), 2, "the last good copy");
    let _down = client::fake().with(OPENAI_CONNECTORS_URL, client::response().status(503));
    assert!(refresh_openai().await.is_err());
    assert_eq!(ranges(&limits, "chatgpt.com").await.len(), 2, "the last good copy");
    // Anthropic's: the dated constant
    assert!(app::auth::platforms::verified(&limits, "claude.ai", "160.79.105.1".parse().unwrap()).await);
    assert!(app::auth::platforms::verified(&limits, "claude.com", "153.61.210.9".parse().unwrap()).await);
    Ok(())
}
