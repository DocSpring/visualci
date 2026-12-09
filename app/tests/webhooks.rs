//! GitHub's webhook: signed deliveries only; merges and closed branches go to the domain once per linked project (by
//! GitHub's repository ID, else URL); installations attach to and detach from linked projects; membership changes
//! queue a recheck of the people they name.

use app::forge::events::{BranchClosed, PullRequestMerged};
use app::forge::webhooks::RecheckAccess;
use app::models::User;
use hmac::{Hmac, Mac};
use laravel::db;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::Sha256;

const SECRET: &str = "github-webhook-test";

/// A GitHub App key made once per run (base64 of its PEM, as VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64 holds it).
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

fn github() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_GITHUB_WEBHOOK_SECRET", SECRET),
            ("VISUALCI_GITHUB_APP_ID", "1"),
            ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key()),
        ])
        .create()
}

fn github_app() -> app::config::GithubApp {
    app::config::GithubApp {
        app_id: Some("1".into()),
        private_key_base64: Some(app_key().into()),
        webhook_secret: None,
    }
}

async fn deliver(app: &Application, kind: &str, event: serde_json::Value) -> TestResponse {
    let body = event.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(body.as_bytes());
    let signature = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    app.post("/webhooks/github")
        .header("x-github-event", kind)
        .header("x-github-delivery", laravel::str::uuid7().to_string())
        .header("x-hub-signature-256", signature)
        .header("content-type", "application/json")
        .body(body)
        .await
}

/// Two organizations' projects linking acme/web: one by GitHub's repository ID, one by URL only.
async fn linked() -> laravel::Result<(i64, i64, i64)> {
    let mut ids = Vec::new();
    for (slug, repository_id) in [("acme", Some("42")), ("other", None)] {
        let org: i64 = db::query!(
            "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
             VALUES (gen_random_uuid(), {slug}, {slug}, now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        let project: i64 = db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, repository_id, \
               forge_installation, created_at, updated_at) \
             VALUES (gen_random_uuid(), {org}, 'web', 'Web', 'github', 'https://github.com/acme/web', {repository_id}, \
               '7', now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        ids.push((org, project));
    }
    Ok((ids[0].0, ids[0].1, ids[1].1))
}

fn repository() -> serde_json::Value {
    json!({ "id": 42, "full_name": "acme/web" })
}

#[laravel::test(app = github)]
async fn an_unsigned_delivery_is_refused(app: Application) {
    app.post("/webhooks/github")
        .header("x-github-event", "ping")
        .header("x-hub-signature-256", "sha256=00")
        .json(json!({}))
        .await
        .assert_status(401);
}

#[laravel::test(app = github)]
async fn a_merge_and_a_deleted_branch_reach_each_linked_project(app: Application) -> laravel::Result<()> {
    let (_, by_id, by_url) = linked().await?;
    let events = laravel::event::fake();
    let merged = json!({
        "action": "closed", "repository": repository(),
        "pull_request": { "merged": true, "merge_commit_sha": "abc123", "base": { "ref": "main" },
          "head": { "ref": "feature", "sha": "def456", "repo": { "full_name": "acme/web" } } },
    });
    deliver(&app, "pull_request", merged).await.assert_ok().assert_json_path("dispatched", 2);
    events.assert_dispatched_times::<PullRequestMerged>(2);
    events.assert_dispatched_where::<PullRequestMerged>(|e| {
        e.project_id == by_id
            && e.head == "feature"
            && e.base == "main"
            && e.merge_commit == "abc123"
            && e.head_sha.as_deref() == Some("def456")
    });
    events.assert_dispatched_where::<PullRequestMerged>(|e| e.project_id == by_url);

    // A fork's branch goes by its label
    let fork = json!({
        "action": "closed", "repository": repository(),
        "pull_request": { "merged": false, "head": { "ref": "main", "label": "octocat:main",
          "repo": { "full_name": "octocat/web" } } },
    });
    deliver(&app, "pull_request", fork).await.assert_ok();
    events.assert_dispatched_where::<BranchClosed>(|e| e.branch == "octocat:main" && e.why == "pull_request");
    let deleted = json!({ "ref": "old", "ref_type": "branch", "repository": repository() });
    deliver(&app, "delete", deleted).await.assert_ok();
    events.assert_dispatched_where::<BranchClosed>(|e| e.branch == "old" && e.why == "branch_deleted");
    Ok(())
}

#[laravel::test(app = github)]
async fn installations_attach_and_detach_and_membership_changes_recheck(app: Application) -> laravel::Result<()> {
    let (org, by_id, _) = linked().await?;
    let jobs = laravel::queue::fake();
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/8", json!({ "id": 8 }))
        .with("api.github.com/app/installations/*", laravel::http::client::response().status(404).json(json!({})));
    // A stale "created" for an installation that's gone attaches nothing
    let stale = json!({ "action": "created", "installation": { "id": 5 }, "repositories": [repository()] });
    deliver(&app, "installation", stale).await.assert_ok().assert_json_path("ignored", "no such installation");
    let installation = |id: i64| async move {
        db::query!("SELECT forge_installation FROM projects WHERE id = {id}").scalar::<Option<String>>().await
    };
    // Removing another installation leaves the project's own alone
    let other = json!({ "action": "deleted", "installation": { "id": 9 }, "repositories": [repository()] });
    deliver(&app, "installation", other).await.assert_ok().assert_json_path("unlinked", 0);
    assert_eq!(installation(by_id).await?.flatten().as_deref(), Some("7"));
    let removed = json!({ "action": "removed", "installation": { "id": 7 }, "repositories_removed": [repository()] });
    deliver(&app, "installation_repositories", removed).await.assert_ok().assert_json_path("unlinked", 2);
    assert_eq!(installation(by_id).await?.flatten(), None);
    let added = json!({ "action": "added", "installation": { "id": 8 }, "repositories_added": [repository()] });
    deliver(&app, "installation_repositories", added).await.assert_ok().assert_json_path("linked", 2);
    assert_eq!(installation(by_id).await?.flatten().as_deref(), Some("8"));

    // A collaborator changed: the person with that GitHub ID is rechecked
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
    let member = json!({ "action": "removed", "member": { "id": 1001 }, "repository": repository() });
    deliver(&app, "member", member).await.assert_ok().assert_json_path("rechecking", 1);
    assert!(jobs.pushed::<RecheckAccess>().iter().any(|j| j.job().user_ids == vec![ada_id]));
    Ok(())
}

#[laravel::test(app = github)]
async fn a_recheck_reads_each_repositorys_collaborators_once(_app: Application) -> laravel::Result<()> {
    let (org, _, _) = linked().await?;
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42", json!({ "full_name": "acme/web" }))
        .with(
            "api.github.com/repositories/42/collaborators*",
            json!([{ "id": 1001, "role_name": "maintain" }, { "id": 2002, "role_name": "read" }]),
        );
    assert_eq!(app::forge::reach::recheck(&github_app(), &[ada_id]).await?, (1, false));
    let role: Option<String> =
        db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {ada_id}")
            .scalar()
            .await?;
    assert_eq!(role.as_deref(), Some("admin"), "maintain is admin");
    github.assert_sent_count(3);
    Ok(())
}

#[laravel::test(app = github)]
async fn a_listing_that_fails_changes_nobody(_app: Application) -> laravel::Result<()> {
    let (org, _, _) = linked().await?;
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
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42", json!({ "full_name": "acme/web" }))
        .with(
            "api.github.com/repositories/42/collaborators*",
            laravel::http::client::response().status(502).json(json!({})),
        );
    assert!(app::forge::reach::recheck(&github_app(), &[ada_id]).await.is_err());
    let role: Option<String> =
        db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {ada_id}")
            .scalar()
            .await?;
    assert_eq!(role.as_deref(), Some("member"), "a partial answer drops nobody");
    Ok(())
}

#[laravel::test(app = github)]
async fn a_renamed_repository_moves_its_links_and_edits_say_whether_it_is_private(
    app: Application,
) -> laravel::Result<()> {
    let (_, by_id, by_url) = linked().await?;
    let events = laravel::event::fake();
    let renamed = json!({
        "action": "renamed", "installation": { "id": 7 }, "repository": { "id": 42, "full_name": "acme/website" },
    });
    deliver(&app, "repository", renamed).await.assert_ok().assert_json_path("moved", 1);
    assert_eq!(urls(&[by_id]).await?, ["https://github.com/acme/website"]);
    // A delivery naming the ID backfills a link that only had the URL
    let edited = json!({ "action": "edited", "repository": { "id": 77, "full_name": "acme/web", "private": true } });
    deliver(&app, "repository", edited).await.assert_ok();
    events.assert_dispatched_where::<app::forge::events::RepositoryVisibilityChanged>(|e| {
        e.project_id == by_url && e.private
    });
    let id: Option<String> = db::query!("SELECT repository_id FROM projects WHERE id = {by_url}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    assert_eq!(id.as_deref(), Some("77"));
    Ok(())
}

/// Two live links by URL only to one repository (a race the index can't see, since neither has its ID yet): a delivery
/// naming its ID gives it to the first of them, and the delivery goes through rather than failing on the index.
#[laravel::test(app = github)]
async fn a_delivery_gives_a_repository_s_id_to_one_link_by_url(app: Application) -> laravel::Result<()> {
    let (org, _, _) = linked().await?;
    let mut ids = Vec::new();
    for slug in ["site", "site2"] {
        let id: i64 = db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, forge_installation, \
               created_at, updated_at) \
             VALUES (gen_random_uuid(), {org}, {slug}, {slug}, 'github', 'https://github.com/acme/site', '7', now(), \
               now()) RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        ids.push(id);
    }
    let edited = json!({ "action": "edited", "repository": { "id": 88, "full_name": "acme/site", "private": true } });
    deliver(&app, "repository", edited).await.assert_ok();
    let (first, second) = (ids[0], ids[1]);
    let held: Vec<Option<String>> =
        db::query!("SELECT repository_id FROM projects WHERE id IN ({first}, {second}) ORDER BY id")
            .select()
            .await?
            .iter()
            .map(|r| r.try_get("repository_id"))
            .collect::<Result<_, _>>()?;
    assert_eq!(held, [Some("88".to_string()), None]);
    Ok(())
}

/// An edit to a repository whose licence GitHub can't name (OpenPDF's SPDX summary, with its licences' texts in the
/// tree) checks it again in a queued job: reading the licence takes more GitHub calls than the webhook's request may
/// make (6 Dec 2026: four edits went over its budget).
#[laravel::test(app = github)]
async fn an_edit_checks_the_licence_again_in_a_queued_job(app: Application) -> laravel::Result<()> {
    use base64::Engine;
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let (_, by_id, by_url) = linked().await?;
    let noassertion = json!({ "key": "other", "spdx_id": "NOASSERTION" });
    let meta_inf = "openpdf-core/src/main/resources/META-INF";
    let _github = laravel::http::client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with(
            "api.github.com/repositories/42/license",
            json!({
                "path": "LICENSE.md",
                "content": b64(include_str!("../src/forge/licences/openpdf-LICENSE.md")),
                "license": noassertion
            }),
        )
        .with(
            "api.github.com/repositories/42/git/trees/master?recursive=1",
            json!({ "truncated": false, "tree": [
                { "path": "LICENSE.md", "type": "blob", "size": 632 },
                { "path": format!("{meta_inf}/LGPL-2.1.md"), "type": "blob", "size": 26203 },
                { "path": format!("{meta_inf}/MPL-2.0.txt"), "type": "blob", "size": 16201 },
            ] }),
        )
        .with(
            &format!("api.github.com/repositories/42/contents/{meta_inf}/LGPL-2.1.md"),
            json!({ "content": b64(include_str!("../src/forge/licences/openpdf-LGPL-2.1.md")) }),
        )
        .with(
            &format!("api.github.com/repositories/42/contents/{meta_inf}/MPL-2.0.txt"),
            json!({ "content": b64(include_str!("../src/forge/licences/openpdf-MPL-2.0.txt")) }),
        )
        .with(
            "api.github.com/repositories/42",
            json!({
                "id": 42, "full_name": "acme/web", "private": false, "default_branch": "master", "license": noassertion
            }),
        );
    let edited = json!({
        "action": "edited", "installation": { "id": 7 },
        "repository": { "id": 42, "full_name": "acme/web", "private": false },
    });
    // Under test a request over its budget answers 500 (`forge::calls`); the queued jobs' calls aren't its own.
    deliver(&app, "repository", edited).await.assert_ok();
    let open_source: bool =
        db::query!("SELECT open_source FROM projects WHERE id = {by_id}").scalar().await?.unwrap_or_default();
    assert!(open_source);
    // A link by URL only doesn't take an ID another live project has: a repository has one project
    let id: Option<String> = db::query!("SELECT repository_id FROM projects WHERE id = {by_url}")
        .scalar::<Option<String>>()
        .await?
        .flatten();
    assert_eq!(id, None);
    Ok(())
}

/// A CI build of `project` for `commit`, still receiving, sent by the GitHub Actions run `run`.
async fn receiving(project_id: i64, commit: &str, run: u64) -> laravel::Result<i64> {
    let project = app::models::Project::find_or_fail(project_id).await?;
    let params: app::domain::builds::CreateParams = serde_json::from_value(json!({
        "commit": commit, "branch": "feature", "mode": "ci",
        "environment_info": { "provider": "github", "job_url": format!("https://github.com/acme/web/actions/runs/{run}") },
    }))?;
    let build = app::domain::builds::create(&project, &params, None)
        .await
        .map_err(|e| laravel::Error::msg(format!("{e:?}")))?;
    Ok(build.id)
}

fn run_ended(commit: &str, run: u64, conclusion: &str) -> serde_json::Value {
    json!({
        "action": "completed", "repository": repository(),
        "workflow_run": { "head_sha": commit, "conclusion": conclusion,
          "html_url": format!("https://github.com/acme/web/actions/runs/{run}") },
    })
}

#[laravel::test(app = github)]
async fn a_cancelled_or_failed_run_closes_the_builds_it_was_sending(app: Application) -> laravel::Result<()> {
    let (_, project, _) = linked().await?;
    let sending = receiving(project, "abc123", 9).await?;
    let other_workflow = receiving(project, "abc123", 10).await?;
    let finalized = receiving(project, "abc123", 9).await?;
    db::query!("UPDATE builds SET state = 'processing', finalized_at = now() WHERE id = {finalized}").update().await?;
    let timed_out = receiving(project, "def456", 11).await?;
    // Closing a build posts its check and updates its pages (BuildChanged): faked here, there's no GitHub
    let events = laravel::event::fake();

    // A run that succeeded, or one still going, closes nothing
    deliver(&app, "workflow_run", run_ended("abc123", 9, "success"))
        .await
        .assert_ok()
        .assert_json_path("ignored", true);
    let in_progress = json!({ "action": "in_progress", "repository": repository(),
        "workflow_run": { "head_sha": "abc123", "html_url": "https://github.com/acme/web/actions/runs/9" } });
    deliver(&app, "workflow_run", in_progress).await.assert_ok().assert_json_path("ignored", true);
    assert_eq!(app::models::Build::find_or_fail(sending).await?.state, "receiving");

    deliver(&app, "workflow_run", run_ended("abc123", 9, "cancelled")).await.assert_ok().assert_json_path("closed", 1);
    let b = app::models::Build::find_or_fail(sending).await?;
    assert_eq!((b.state.as_str(), b.conclusion.as_deref()), ("failed", Some("failed")));
    let error = b.error.unwrap_or_default();
    assert!(error.starts_with("The CI run sending this build was cancelled, so "), "{error}");
    assert!(error.contains("https://github.com/acme/web/actions/runs/9"), "{error}");
    // Another workflow's build on the same commit, and a build already finalized, are left alone
    assert_eq!(app::models::Build::find_or_fail(other_workflow).await?.state, "receiving");
    assert_eq!(app::models::Build::find_or_fail(finalized).await?.state, "processing");
    // Delivered twice: nothing more to close
    deliver(&app, "workflow_run", run_ended("abc123", 9, "cancelled")).await.assert_ok().assert_json_path("closed", 0);

    deliver(&app, "workflow_run", run_ended("def456", 11, "timed_out")).await.assert_ok().assert_json_path("closed", 1);
    let error = app::models::Build::find_or_fail(timed_out).await?.error.unwrap_or_default();
    assert!(error.starts_with("The CI run sending this build timed out, so "), "{error}");
    events.assert_dispatched_times::<app::events::BuildChanged>(2);
    events.assert_dispatched_where::<app::events::BuildChanged>(|e| e.build_id == sending);
    Ok(())
}

/// The URL of each of these projects.
async fn urls(projects: &[i64]) -> laravel::Result<Vec<String>> {
    let mut out = Vec::new();
    for &id in projects {
        let url: Option<String> = db::query!("SELECT repository_url FROM projects WHERE id = {id}").scalar().await?;
        out.push(url.unwrap_or_default());
    }
    Ok(out)
}

/// An `installation_target` delivery: installation 7's account renamed from `from` to `to`.
fn renamed(from: &str, to: &str) -> serde_json::Value {
    json!({
        "action": "renamed", "target_type": "Organization", "installation": { "id": 7 },
        "account": { "id": 5005, "login": to, "type": "Organization" },
        "changes": { "login": { "from": from } },
    })
}

/// GitHub's App API, saying installation 7's account is called `login` now.
fn account_now(login: &str) -> laravel::http::client::HttpFake {
    laravel::http::client::fake()
        .with("api.github.com/app/installations/7", json!({ "id": 7, "account": { "id": 5005, "login": login } }))
        .prevent_stray_requests()
}

/// Installation 7 on `acme`, with a project linked to acme/web through it and acme/web in Ada's repository picker.
/// Returns the project.
async fn installed_on(login: &str) -> laravel::Result<i64> {
    let (_, by_id, _) = linked().await?;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type) \
         VALUES ('7', '5005', {login}, 'Organization')"
    )
    .insert()
    .await?;
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO user_repositories (user_id, installation_id, repository_id, full_name, permission) \
         VALUES ({ada_id}, '7', '42', 'acme/web', 'admin')"
    )
    .insert()
    .await?;
    Ok(by_id)
}

/// What a rename can change: installation 7's login, the project's URL and the picker's cached name.
async fn rename_state(project: i64) -> laravel::Result<(String, String, String)> {
    let login: Option<String> =
        db::query!("SELECT account_login FROM github_installations WHERE installation_id = '7'").scalar().await?;
    let name: Option<String> = db::query!("SELECT full_name FROM user_repositories").scalar().await?;
    Ok((login.unwrap_or_default(), urls(&[project]).await?.remove(0), name.unwrap_or_default()))
}

/// A rename delivered late (the recovery job redelivers missed deliveries) after a newer one: `acme→beta`, then
/// `beta→acme`, then `acme→beta` again. Its logins can't tell it from a new rename, so GitHub is asked what the
/// account is called now (`acme`), and the stale delivery changes nothing.
#[laravel::test(app = github)]
async fn a_late_rename_after_a_newer_one_changes_nothing(app: Application) -> laravel::Result<()> {
    let project = installed_on("acme").await?;
    let now = ("acme".to_string(), "https://github.com/acme/web".to_string(), "acme/web".to_string());
    let _github = account_now("acme");
    deliver(&app, "installation_target", renamed("acme", "beta"))
        .await
        .assert_ok()
        .assert_json_path("moved", 0)
        .assert_json_path("installation", "stale");
    assert_eq!(rename_state(project).await?, now);

    // Once GitHub says `beta`, the rename applies; redelivered, it moves nothing further
    let _github = account_now("beta");
    for _ in 0..2 {
        deliver(&app, "installation_target", renamed("acme", "beta"))
            .await
            .assert_ok()
            .assert_json_path("installation", "renamed");
    }
    assert_eq!(
        rename_state(project).await?,
        ("beta".to_string(), "https://github.com/beta/web".to_string(), "beta/web".to_string())
    );
    Ok(())
}

/// Two quick renames, `acme→beta→gamma`, both delivered once GitHub already says `gamma`: the first is stale and
/// ignored, and the second, though VisualCI still has `acme` and the delivery says `beta`, moves everything to `gamma`.
/// A lost delivery (only `beta→gamma` arrives) ends the same way.
#[laravel::test(app = github)]
async fn quick_renames_and_a_lost_delivery_end_at_githubs_name(app: Application) -> laravel::Result<()> {
    let project = installed_on("acme").await?;
    let gamma = ("gamma".to_string(), "https://github.com/gamma/web".to_string(), "gamma/web".to_string());
    let _github = account_now("gamma");
    deliver(&app, "installation_target", renamed("acme", "beta"))
        .await
        .assert_ok()
        .assert_json_path("installation", "stale");
    deliver(&app, "installation_target", renamed("beta", "gamma"))
        .await
        .assert_ok()
        .assert_json_path("moved", 2)
        .assert_json_path("installation", "renamed");
    assert_eq!(rename_state(project).await?, gamma);

    // Lost delivery: back at acme, and only beta→gamma arrives
    db::query!("UPDATE github_installations SET account_login = 'acme'").update().await?;
    db::query!("UPDATE projects SET repository_url = 'https://github.com/acme/web' WHERE forge_installation = '7'")
        .update()
        .await?;
    db::query!("UPDATE user_repositories SET full_name = 'acme/web'").update().await?;
    deliver(&app, "installation_target", renamed("beta", "gamma")).await.assert_ok().assert_json_path("moved", 2);
    assert_eq!(rename_state(project).await?, gamma);
    Ok(())
}

/// A login that isn't one (a path, empty, longer than GitHub allows) is never stored or put into URLs: not from a
/// rename, and not from an installation's account.
#[laravel::test(app = github)]
async fn a_rename_to_a_login_that_isnt_one_changes_nothing(app: Application) -> laravel::Result<()> {
    let project = installed_on("acme").await?;
    let now = ("acme".to_string(), "https://github.com/acme/web".to_string(), "acme/web".to_string());
    let long = "a".repeat(101);
    for bad in ["../x", "", long.as_str()] {
        let _github = account_now(bad);
        deliver(&app, "installation_target", renamed("acme", bad)).await.assert_ok();
        deliver(&app, "installation_target", renamed(bad, "acme")).await.assert_ok();
        assert_eq!(rename_state(project).await?, now, "{bad:?}");
    }
    // An installation made on an account whose login isn't one isn't recorded
    let _github = laravel::http::client::fake().prevent_stray_requests();
    let created = json!({
        "action": "created", "installation": { "id": 8, "account": { "id": 6006, "login": "../x", "type": "User" } },
        "sender": { "id": 1001 },
    });
    deliver(&app, "installation", created).await.assert_ok();
    let recorded: Option<i64> =
        db::query!("SELECT count(*) FROM github_installations WHERE installation_id = '8'").scalar().await?;
    assert_eq!(recorded, Some(0));
    Ok(())
}

/// The account the App is installed on is renamed (`installation_target`): GitHub sends nothing per repository, so
/// the installation's login and the URLs of its projects under the old login (any case) follow from this delivery.
/// Another account's repositories, and another installation's projects, stay as they were.
#[laravel::test(app = github)]
async fn a_renamed_account_moves_its_installations_projects(app: Application) -> laravel::Result<()> {
    let (org, by_id, by_url) = linked().await?;
    let mut others = Vec::new();
    for (url, installation) in [
        ("https://github.com/ACME/docs", "7"),
        ("https://github.com/acmeco/x", "7"),
        ("https://github.com/acme/web", "9"),
    ] {
        let slug = format!("p{}", others.len());
        let id: i64 = db::query!(
            "INSERT INTO projects (pid, organization_id, slug, name, forge, repository_url, forge_installation, \
               created_at, updated_at) \
             VALUES (gen_random_uuid(), {org}, {slug}, {slug}, 'github', {url}, {installation}, now(), now()) \
             RETURNING id"
        )
        .scalar()
        .await?
        .unwrap();
        others.push(id);
    }
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type) \
         VALUES ('7', '5005', 'acme', 'Organization')"
    )
    .insert()
    .await?;
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "INSERT INTO user_repositories (user_id, installation_id, repository_id, full_name, permission) \
         VALUES ({ada_id}, '7', '42', 'acme/web', 'admin')"
    )
    .insert()
    .await?;

    let _github = account_now("acmehq");
    deliver(&app, "installation_target", renamed("acme", "acmehq"))
        .await
        .assert_ok()
        .assert_json_path("moved", 3)
        .assert_json_path("installation", "renamed");
    assert_eq!(
        urls(&[by_id, by_url, others[0], others[1], others[2]]).await?,
        [
            "https://github.com/acmehq/web",
            "https://github.com/acmehq/web",
            "https://github.com/acmehq/docs",
            "https://github.com/acmeco/x",
            "https://github.com/acme/web",
        ]
    );
    let login: Option<String> =
        db::query!("SELECT account_login FROM github_installations WHERE installation_id = '7'").scalar().await?;
    assert_eq!(login.as_deref(), Some("acmehq"));
    let name: Option<String> =
        db::query!("SELECT full_name FROM user_repositories WHERE user_id = {ada_id}").scalar().await?;
    assert_eq!(name.as_deref(), Some("acmehq/web"), "the repository picker shows the new name");
    Ok(())
}

/// A webhook's call to GitHub is given up well inside the 30-second request limit, so a slow GitHub fails the delivery
/// (the redelivery job sends it again) instead of the request timing out (7 Dec 2026, VISUALCI-PROD-SERVER-7).
#[tokio::test(start_paused = true)]
async fn a_webhooks_call_to_github_gives_up_inside_the_request_limit() {
    use app::forge::webhooks::{INLINE_GITHUB_SECONDS, inline_github};
    let started = tokio::time::Instant::now();
    let answer = inline_github(std::future::pending::<laravel::Result<bool>>()).await;
    assert!(answer.is_err());
    assert_eq!(started.elapsed().as_secs(), INLINE_GITHUB_SECONDS);
    const _: () = assert!(INLINE_GITHUB_SECONDS < 30, "inside the request limit");
    assert!(inline_github(async { Ok(true) }).await.unwrap(), "an answer in time passes through");
}
