//! What VisualCI posts to a linked project's forge: a check per suite and one comment per pull request, kept up to
//! date as builds change. The comment's Markdown is compared with golden files in `tests/goldens/`; run with
//! `VISUALCI_GOLDEN_UPDATE=1` to rewrite them after a change you meant, and read the diff.

use app::domain::builds::Stats;
use app::domain::reviews::Shown;
use app::events::BuildChanged;
use app::forge::checks::check_state;
use app::forge::pr_comment::{Change, MARKER, Suite, UNSTABLE, posts, render};
use app::models::{Build, User};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

/// The golden file `tests/goldens/<name>` says `body`, or is rewritten with it under `VISUALCI_GOLDEN_UPDATE=1`.
fn golden(name: &str, body: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens").join(name);
    if std::env::var("VISUALCI_GOLDEN_UPDATE").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("no golden {name}: run with VISUALCI_GOLDEN_UPDATE=1 to write it, then read it"));
    assert_eq!(body, expected, "the {name} golden differs: run with VISUALCI_GOLDEN_UPDATE=1 if the change is meant");
}

fn suite(state: &str, stats: Stats) -> Suite {
    Suite { name: "default".into(), state: state.into(), stats, ..Default::default() }
}

#[test]
fn nothing_changed_gets_no_new_comment_unless_the_project_asks() {
    let clean = [suite("completed", Stats { unchanged: 40, total: 40, ..Default::default() })];
    assert!(!posts(false, false, &clean), "no comment for an unchanged pull request");
    assert!(posts(false, true, &clean), "with comment_when_unchanged on");
    assert!(posts(true, false, &clean), "a comment already there is still updated");
    for stats in [
        Stats { changed: 1, ..Default::default() },
        Stats { added: 1, ..Default::default() },
        Stats { removed: 1, ..Default::default() },
        Stats { failed: 1, ..Default::default() },
    ] {
        assert!(posts(false, false, &[suite("completed", stats)]), "changes are always posted");
    }
    // One suite clean, another with a change; a build still processing or one that failed isn't "unchanged"
    let mixed = [clean[0].clone(), suite("completed", Stats { changed: 2, ..Default::default() })];
    assert!(posts(false, false, &mixed));
    assert!(posts(false, false, &[suite("processing", Stats::default())]));
    let errored = Suite { error: Some("out of credits".into()), ..suite("failed", Stats::default()) };
    assert!(posts(false, false, &[errored]));
}

#[test]
fn the_comment_shows_counts_images_and_removals() {
    let image = |name: &str, state: &str, before: Option<&str>, after: Option<&str>| Change {
        name: name.into(),
        state: state.into(),
        kind: "image".into(),
        before: before.map(Into::into),
        after: after.map(Into::into),
        // A changed page has its boxed overlay and close-ups; an added one only its image
        boxed: before.map(|_| "https://boxed".into()),
        // The whole of `icon` changed: its boxed image is its before and after side by side, with no close-up
        closeup: before.filter(|_| name != "icon").map(|_| ("https://zoom-before".into(), "https://zoom-after".into())),
        moved: name == "list",
        whole: name == "icon",
        rows: (name == "list").then_some([29_519, 30_480, 52_000]),
        masked: usize::from(name == "home|1440"),
        text_only: false,
        unstable: false,
    };
    let web = Suite {
        project: "acme/web".into(),
        name: "default".into(),
        number: 12,
        url: "https://app.visualci.com/acme/web/builds/12".into(),
        state: "completed".into(),
        review_state: "pending".into(),
        stats: Stats { changed: 3, removed: 1, unchanged: 40, total: 44, ..Default::default() },
        changes: vec![
            image("home|1440", "changed", Some("https://b"), Some("https://a")),
            image("cart", "added", None, Some("https://c")),
            image("list", "changed", Some("https://lb"), Some("https://la")),
            image("icon", "changed", Some("https://ib"), Some("https://ia")),
            Change { name: "api.json".into(), state: "changed".into(), kind: "text".into(), ..Default::default() },
        ],
        more_changes: 3,
        removed: vec!["old".into()],
        pr_vs_base: Some("3 changed, 1 removed since #10, across 2 builds · 1 not approved yet".into()),
        ..Default::default()
    };
    let pdf = Suite {
        project: "acme/web".into(),
        name: "pdf".into(),
        number: 13,
        url: "https://app.visualci.com/acme/web/builds/13".into(),
        state: "completed".into(),
        review_state: "auto_approved".into(),
        stats: Stats { unchanged: 8, total: 8, ..Default::default() },
        ..Default::default()
    };
    let body = render(&[web, pdf], "PR");
    assert!(body.starts_with(MARKER), "{body}");
    golden("pr_comment.md", &body);
}

/// A PDF page that draws the same pixels with other text (an OCR layer redone) is a change, and its row says why its
/// image shows none (DocSpring/visualci#474).
#[test]
fn the_comment_says_a_text_only_page_changed_its_text() {
    let scan = Change {
        name: "scans/invoice".into(),
        state: "changed".into(),
        kind: "document".into(),
        before: Some("https://before".into()),
        after: Some("https://after".into()),
        text_only: true,
        ..Default::default()
    };
    let suite = Suite { name: "pdf".into(), state: "completed".into(), changes: vec![scan], ..Default::default() };
    let body = render(&[suite], "PR");
    assert!(body.contains("The same pixels with other text: its text diff is in the build."), "{body}");
}

/// A build that hasn't received anything says so, never "16 removed" (a Fleetlayer job sent nothing, sc-9177).
#[test]
fn the_comment_says_when_nothing_was_received() {
    let line = |state: &str, received_nothing: bool| {
        let stats = Stats { removed: 16, total: 16, ..Default::default() };
        let stats = if state == "receiving" { Stats::default() } else { stats };
        let error = Some("No snapshots".into());
        let suite =
            Suite { name: "ios".into(), state: state.into(), stats, error, received_nothing, ..Default::default() };
        render(&[suite], "PR")
    };
    assert!(line("receiving", false).contains("nothing received yet · comparing…"), "{}", line("receiving", false));
    // Finalized with nothing: completed, its base's 16 snapshots recorded removed
    let finalized = line("completed", true);
    assert!(finalized.contains("· nothing received ·") && !finalized.contains("16 removed"), "{finalized}");
}

/// A build still comparing says how much it has received, never what looks removed before the base's snapshots are
/// matched: a build caught mid-upload said "60 removed" and finished with 60 unchanged (8 Dec 2026).
#[test]
fn a_build_still_comparing_counts_what_it_received_and_names_nothing_removed() {
    let suite = |state: &str| Suite {
        name: "android".into(),
        state: state.into(),
        stats: Stats { removed: 60, unchanged: 12, total: 72, ..Default::default() },
        removed: vec!["screens/home".into()],
        ..Default::default()
    };
    for state in ["receiving", "processing"] {
        let body = render(&[suite(state)], "PR");
        assert!(body.contains("· 12 received so far · comparing…"), "{body}");
        assert!(!body.contains("removed") && !body.contains("Removed:"), "{body}");
    }
    let empty = Suite { stats: Stats { removed: 60, total: 60, ..Default::default() }, ..suite("processing") };
    assert!(render(&[empty], "PR").contains("· nothing received yet · comparing…"));
    // Finished: what really was removed is named
    let done = render(&[suite("completed")], "PR");
    assert!(done.contains("60 removed") && done.contains("Removed: `screens/home`"), "{done}");
}

/// An agent's approval says it was the agent, for its person, never the person alone (Nathan, 2 Dec 2026).
#[test]
fn the_comment_says_who_approved_and_why() {
    let suite = Suite {
        project: "acme/web".into(),
        name: "default".into(),
        number: 12,
        url: "https://app.visualci.com/acme/web/builds/12".into(),
        state: "completed".into(),
        review_state: "approved".into(),
        stats: Stats { changed: 2, total: 2, ..Default::default() },
        review: Some(Shown {
            action: "approve".into(),
            by: "Claude Code for Ada Lovelace".into(),
            note: Some("The new header, as asked.".into()),
            snapshots: 2,
            created_at: String::new(),
        }),
        ..Default::default()
    };
    golden("pr_comment_approved.md", &render(&[suite], "MR"));
}

/// An unstable snapshot says so in its row, and the comment says once what that means; a stable one says nothing.
#[test]
fn an_unstable_snapshot_says_so() {
    let change = |name: &str, unstable: bool| Change {
        name: name.into(),
        state: "changed".into(),
        kind: "image".into(),
        unstable,
        ..Default::default()
    };
    let suite = |changes| Suite {
        project: "acme/web".into(),
        name: "default".into(),
        number: 12,
        url: "https://app.visualci.com/acme/web/builds/12".into(),
        state: "completed".into(),
        review_state: "pending".into(),
        stats: Stats { changed: 2, total: 2, ..Default::default() },
        changes,
        ..Default::default()
    };
    let body = render(&[suite(vec![change("clock", true), change("home", false)])], "PR");
    assert!(body.contains("`clock` (changed, unstable)"), "{body}");
    assert!(body.contains("`home` (changed)"), "{body}");
    assert_eq!(body.matches(UNSTABLE).count(), 1, "{body}");
    let body = render(&[suite(vec![change("home", false)])], "PR");
    assert!(!body.contains("unstable") && !body.contains(UNSTABLE), "{body}");
    // One that isn't among the images is counted in the row that names the rest, and the note still explains it.
    let body = render(&[Suite { more_changes: 3, more_unstable: 1, ..suite(vec![change("home", false)]) }], "PR");
    assert!(body.contains("| and 3 more (1 unstable) in [the build]"), "{body}");
    assert_eq!(body.matches(UNSTABLE).count(), 1, "{body}");
}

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

fn github_app() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_GITHUB_APP_ID", "1")
        .with_env("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key())
        .create()
}

/// A build's stats, every count given (a missing one makes the whole thing unreadable).
fn counts(changed: usize, unchanged: usize) -> serde_json::Value {
    serde_json::to_value(Stats { total: changed + unchanged, changed, unchanged, ..Default::default() }).unwrap()
}

/// `acme/web` linked to github.com/acme/web through installation 7, and a CI build of pull request 5 with `stats`.
async fn linked_build(stats: serde_json::Value) -> laravel::Result<Build> {
    let org = fixtures::organization("acme").await?;
    let web = fixtures::project(&org, "web").await?;
    let id = web.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', repository_id = '42', \
           forge_installation = '7' WHERE id = {id}"
    )
    .update()
    .await?;
    pull_request_build(id, 1, "abc123", stats).await
}

/// A completed CI build of pull request 5 on the `feature` branch, waiting for review.
async fn pull_request_build(
    project_id: i64,
    number: i32,
    commit_sha: &str,
    stats: serde_json::Value,
) -> laravel::Result<Build> {
    let build = create!(Build {
        pid: laravel::str::uuid7(),
        project_id: project_id,
        number: number,
        commit_sha: commit_sha,
        branch: "feature",
        pr_number: Some(5),
        mode: "ci",
        state: "completed",
        review_state: "pending",
        stats: stats,
        base_build_id: None,
    })
    .await?;
    Ok(build)
}

/// GitHub's rules for a check run's body (its REST schema): `conclusion`, when there, is one of its values and never
/// null, and a completed check has one. GitHub answers 422 otherwise, as it did to every check waiting for review on
/// 3 Dec 2026 (`"conclusion": null`).
fn github_check_run_problem(body: &serde_json::Value) -> Option<String> {
    const CONCLUSIONS: [&str; 7] =
        ["success", "failure", "neutral", "cancelled", "timed_out", "action_required", "skipped"];
    let status = body["status"].as_str().unwrap_or("queued");
    match body.get("conclusion") {
        Some(serde_json::Value::String(c)) if CONCLUSIONS.contains(&c.as_str()) => None,
        Some(other) => Some(format!("For properties/conclusion, {other} is not a member of {CONCLUSIONS:?}")),
        None if status == "completed" => Some("a completed check run needs a conclusion".to_string()),
        None => None,
    }
}

fn github() -> client::HttpFake {
    client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/check-runs", |request: &client::Request| {
            let body: serde_json::Value = request.json().unwrap_or_default();
            match github_check_run_problem(&body) {
                Some(problem) => client::response().status(422).json(json!({ "message": problem })),
                None => client::response().json(json!({ "id": 900 })),
            }
        })
        .with("api.github.com/repositories/42/issues/5/comments", json!({ "id": 700 }))
        .with("api.github.com/repositories/42/commits/*", json!({ "total_count": 0, "check_runs": [] }))
}

#[laravel::test(app = github_app)]
async fn a_changed_build_gets_a_waiting_check_and_a_comment(_app: Application) -> laravel::Result<()> {
    let build = linked_build(counts(1, 2)).await?;
    let github = github();
    BuildChanged { build_id: build.id }.dispatch().await?;

    let sent = github.sent();
    let check = sent.iter().find(|r| r.url().ends_with("/check-runs")).expect("a check run");
    let check: serde_json::Value = check.json().unwrap();
    assert_eq!(check["name"], "VisualCI");
    assert_eq!(check["head_sha"], "abc123");
    assert_eq!(check["status"], "in_progress");
    assert!(check.get("conclusion").is_none(), "no conclusion yet, so none sent (GitHub refuses null): {check}");
    assert_eq!(check["output"]["title"], "1 change waiting for review");
    assert!(check["output"]["summary"].as_str().unwrap().contains("**To review:**"), "{check}");
    let comment = sent.iter().find(|r| r.url().ends_with("/issues/5/comments")).expect("a comment");
    let body: serde_json::Value = comment.json().unwrap();
    assert!(body["body"].as_str().unwrap().contains("· 1 changed, 2 unchanged · waiting for review"), "{body}");

    let build_id = build.id;
    let check_id: Option<String> =
        db::query!("SELECT forge_check_id FROM builds WHERE id = {build_id}").scalar().await?;
    assert_eq!(check_id.as_deref(), Some("900"), "the next update edits the same check run");
    let comments: Option<i64> = db::query!("SELECT count(*) FROM pr_comments WHERE pr_number = 5").scalar().await?;
    assert_eq!(comments, Some(1));
    Ok(())
}

/// A check run GitHub created whose ID wasn't saved (a timeout after it answered, a crash) is found by name on the
/// commit and edited, not posted again beside it: two "VisualCI" checks, the stale one pending, could block a merge.
#[laravel::test(app = github_app)]
async fn a_check_run_whose_id_wasnt_saved_is_found_by_name_and_edited(_app: Application) -> laravel::Result<()> {
    let build = linked_build(counts(1, 2)).await?;
    let runs = json!({ "total_count": 2, "check_runs": [
        { "id": 811, "name": "VisualCI", "head_sha": "abc123" },
        { "id": 812, "name": "VisualCI: pdf", "head_sha": "abc123" },
    ]});
    let github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/commits/abc123/check-runs*", runs)
        .with("api.github.com/repositories/42/check-runs/811", json!({ "id": 811 }))
        .with("api.github.com/repositories/42/issues/5/comments*", json!({ "id": 700 }))
        .prevent_stray_requests();
    BuildChanged { build_id: build.id }.dispatch().await?;

    let calls: Vec<(String, String)> =
        github.sent().iter().map(|r| (r.method().to_string(), r.url().to_string())).collect();
    let lookup = calls.iter().find(|(_, u)| u.contains("/commits/abc123/check-runs")).expect("a lookup by name");
    assert_eq!(lookup.0, "GET");
    assert_eq!(
        lookup.1,
        "https://api.github.com/repositories/42/commits/abc123/check-runs?check_name=VisualCI&app_id=1&filter=all"
    );
    assert!(
        calls.contains(&("PATCH".into(), "https://api.github.com/repositories/42/check-runs/811".into())),
        "{calls:?}"
    );
    assert!(!calls.iter().any(|(m, u)| m == "POST" && u.ends_with("/check-runs")), "no second check run: {calls:?}");
    let build_id = build.id;
    let check_id: Option<String> =
        db::query!("SELECT forge_check_id FROM builds WHERE id = {build_id}").scalar().await?;
    assert_eq!(check_id.as_deref(), Some("811"), "its ID saved, so the next update needs no lookup");
    Ok(())
}

/// Another build's check run on the same commit (a re-run, a push and its pull request) stays that build's: a new build
/// with no ID saved posts its own rather than taking it over, so neither's later updates overwrite the other's verdict.
/// A rate-limited lookup waits like the post would, rather than posting beside a run it couldn't look for.
#[laravel::test(app = github_app)]
async fn another_builds_check_run_on_the_commit_isnt_taken_over(_app: Application) -> laravel::Result<()> {
    let first = linked_build(counts(1, 2)).await?;
    let (project_id, first_id) = (first.project_id, first.id);
    db::query!("UPDATE builds SET forge_check_id = '811' WHERE id = {first_id}").update().await?;
    let rerun = pull_request_build(project_id, 2, "abc123", counts(1, 2)).await?;
    let runs = json!({ "total_count": 1, "check_runs": [{ "id": 811, "name": "VisualCI", "head_sha": "abc123" }] });

    let limited = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/commits/*", client::response().status(429).header("retry-after", "5"))
        .with("api.github.com/repositories/42/*", json!({ "id": 900 }));
    let _ = BuildChanged { build_id: rerun.id }.dispatch().await;
    let posted = limited.sent().iter().any(|r| r.method() == "POST" && r.url().ends_with("/check-runs"));
    assert!(!posted, "nothing posted while the lookup is rate limited");
    drop(limited);

    let github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/commits/*", runs)
        .with("api.github.com/repositories/42/check-runs", json!({ "id": 900 }))
        .with("api.github.com/repositories/42/issues/5/comments*", json!({ "id": 700 }));
    BuildChanged { build_id: rerun.id }.dispatch().await?;
    let calls: Vec<(String, String)> =
        github.sent().iter().map(|r| (r.method().to_string(), r.url().to_string())).collect();
    assert!(calls.iter().any(|(m, u)| m == "POST" && u.ends_with("/repositories/42/check-runs")), "{calls:?}");
    assert!(!calls.iter().any(|(m, u)| m == "PATCH" && u.contains("/check-runs/811")), "{calls:?}");
    let rerun_id = rerun.id;
    let saved: Option<String> = db::query!("SELECT forge_check_id FROM builds WHERE id = {rerun_id}").scalar().await?;
    assert_eq!(saved.as_deref(), Some("900"), "its own check run");
    Ok(())
}

/// GitHub's permanent repository ID addresses the repository, so a repository or organization renamed since it was
/// linked (its stored URL stale, which GitHub answers with a redirect VisualCI doesn't follow) still gets its check and
/// comment. (5 Dec 2026: the `visualci-com` organization became `visualcihq`.)
#[laravel::test(app = github_app)]
async fn a_renamed_repository_still_gets_its_check_and_comment(_app: Application) -> laravel::Result<()> {
    let build = linked_build(counts(1, 2)).await?;
    let project_id = build.project_id;
    db::query!("UPDATE projects SET repository_url = 'https://github.com/old-org/web' WHERE id = {project_id}")
        .update()
        .await?;
    let github = github()
        .with("api.github.com/repositories/42/issues/5/comments?*", json!([]))
        .with("api.github.com/repos/*", client::response().status(301).json(json!({ "message": "Moved Permanently" })))
        .prevent_stray_requests();
    BuildChanged { build_id: build.id }.dispatch().await?;

    let sent = github.sent();
    let urls: Vec<&str> = sent.iter().map(|r| r.url()).collect();
    assert!(urls.contains(&"https://api.github.com/repositories/42/check-runs"), "{urls:?}");
    assert!(urls.contains(&"https://api.github.com/repositories/42/issues/5/comments"), "{urls:?}");
    assert!(!urls.iter().any(|u| u.contains("/repos/")), "nothing by the stale name: {urls:?}");
    let build_id = build.id;
    let check_id: Option<String> =
        db::query!("SELECT forge_check_id FROM builds WHERE id = {build_id}").scalar().await?;
    assert_eq!(check_id.as_deref(), Some("900"));
    Ok(())
}

/// The check and comment posted before a rename are updated after it by the repository's ID too: the check run is
/// PATCHed (`forge_check_id` set) and the comment edited at `/repositories/42/...`, never at the stale name.
#[laravel::test(app = github_app)]
async fn after_a_rename_the_existing_check_and_comment_are_edited_by_id(_app: Application) -> laravel::Result<()> {
    let build = linked_build(counts(1, 2)).await?;
    let first = github().with("api.github.com/repositories/42/issues/5/comments?*", json!([]));
    BuildChanged { build_id: build.id }.dispatch().await?;
    drop(first);
    let (build_id, project_id) = (build.id, build.project_id);
    let check_id: Option<String> =
        db::query!("SELECT forge_check_id FROM builds WHERE id = {build_id}").scalar().await?;
    assert_eq!(check_id.as_deref(), Some("900"));
    let comment_id: Option<String> =
        db::query!("SELECT forge_comment_id FROM pr_comments WHERE pr_number = 5").scalar().await?;
    assert_eq!(comment_id.as_deref(), Some("700"));

    db::query!("UPDATE projects SET repository_url = 'https://github.com/old-org/web' WHERE id = {project_id}")
        .update()
        .await?;
    db::query!("UPDATE builds SET review_state = 'approved' WHERE id = {build_id}").update().await?;
    let github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/check-runs/900", json!({ "id": 900 }))
        .with("api.github.com/repositories/42/issues/comments/700", json!({ "id": 700 }))
        .with("api.github.com/repos/*", client::response().status(301).json(json!({ "message": "Moved Permanently" })))
        .prevent_stray_requests();
    BuildChanged { build_id }.dispatch().await?;

    let sent = github.sent();
    let calls: Vec<(String, String)> = sent.iter().map(|r| (r.method().to_string(), r.url().to_string())).collect();
    let patched = |url: &str| calls.iter().any(|(m, u)| m == "PATCH" && u == url);
    assert!(patched("https://api.github.com/repositories/42/check-runs/900"), "{calls:?}");
    assert!(patched("https://api.github.com/repositories/42/issues/comments/700"), "{calls:?}");
    assert!(!calls.iter().any(|(_, u)| u.contains("/repos/")), "nothing by the stale name: {calls:?}");
    Ok(())
}

/// A link whose repository ID isn't known yet still posts, by its `owner/name`.
#[laravel::test(app = github_app)]
async fn a_link_without_its_repository_id_posts_by_name(_app: Application) -> laravel::Result<()> {
    let build = linked_build(counts(1, 2)).await?;
    let project_id = build.project_id;
    db::query!("UPDATE projects SET repository_id = NULL WHERE id = {project_id}").update().await?;
    let github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repos/acme/web/check-runs", json!({ "id": 900 }))
        .with("api.github.com/repos/acme/web/issues/5/comments?*", json!([]))
        .with("api.github.com/repos/acme/web/issues/5/comments", json!({ "id": 700 }))
        .prevent_stray_requests();
    BuildChanged { build_id: build.id }.dispatch().await?;

    let urls: Vec<String> = github.sent().iter().map(|r| r.url().to_string()).collect();
    assert!(urls.iter().any(|u| u == "https://api.github.com/repos/acme/web/check-runs"), "{urls:?}");
    assert!(urls.iter().any(|u| u == "https://api.github.com/repos/acme/web/issues/5/comments"), "{urls:?}");
    Ok(())
}

#[laravel::test(app = github_app)]
async fn an_unchanged_pull_request_gets_a_passing_check_and_no_comment(_app: Application) -> laravel::Result<()> {
    let build = linked_build(counts(0, 3)).await?;
    let build_id = build.id;
    db::query!("UPDATE builds SET conclusion = 'unchanged', review_state = 'auto_approved' WHERE id = {build_id}")
        .update()
        .await?;
    let github = github();
    BuildChanged { build_id }.dispatch().await?;

    let sent = github.sent();
    let check: serde_json::Value =
        sent.iter().find(|r| r.url().ends_with("/check-runs")).expect("a check run").json().unwrap();
    assert_eq!((check["status"].as_str(), check["conclusion"].as_str()), (Some("completed"), Some("success")));
    assert!(!sent.iter().any(|r| r.url().contains("/comments")), "no comment when nothing changed");
    Ok(())
}

#[laravel::test]
async fn the_check_says_what_state_the_build_is_in(_app: Application) -> laravel::Result<()> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let _ = ada;
    let mut build = linked_build(counts(2, 3)).await?;
    let project = app::models::Project::find_or_fail(build.project_id).await?;
    let state = |b: &Build, by: Option<i32>| check_state(b, &project, by);
    assert_eq!(state(&build, None), ("in_progress".into(), None, "2 changes waiting for review".into()));
    build.review_state = "approved".into();
    assert_eq!(state(&build, None), ("completed".into(), Some("success".into()), "2 changes approved".into()));
    build.review_state = "superseded".into();
    assert_eq!(state(&build, Some(4)), ("completed".into(), Some("neutral".into()), "Superseded by #4".into()));
    build.state = "failed".into();
    build.error = Some("The organization is out of credits, so the build stopped".into());
    build.stats = counts(0, 0);
    assert_eq!(
        state(&build, None),
        ("completed".into(), Some("failure".into()), "The organization is out of credits".into())
    );
    Ok(())
}

/// One of a thing is "1 change", "1 snapshot", never "1 changes" (sc-11291, from a newcomer's first run).
#[laravel::test]
async fn the_check_counts_one_change_in_the_singular(_app: Application) -> laravel::Result<()> {
    let mut build = linked_build(counts(1, 0)).await?;
    let project = app::models::Project::find_or_fail(build.project_id).await?;
    let title = |b: &Build| check_state(b, &project, None).2;
    assert_eq!(title(&build), "1 change waiting for review");
    build.review_state = "approved".into();
    assert_eq!(title(&build), "1 change approved");
    build.stats = counts(0, 1);
    build.conclusion = Some("unchanged".into());
    assert_eq!(title(&build), "1 snapshot unchanged");
    Ok(())
}

/// A CI build with no uploads for its project's receive timeout (sc-8896) completes its check as GitHub's `timed_out`,
/// titled with its error's first clause, and the summary links the CI job that stopped.
#[laravel::test(app = github_app)]
async fn a_timed_out_build_gets_a_timed_out_check_linking_its_job(_app: Application) -> laravel::Result<()> {
    let build = linked_build(counts(0, 0)).await?;
    let (id, job) = (build.id, "https://github.com/acme/web/actions/runs/9");
    db::query!(
        "UPDATE builds SET state = 'receiving', review_state = 'none', \
           environment_info = jsonb_build_object('provider', 'github', 'job_url', {job}::TEXT), \
           updated_at = now() - interval '61 minutes', created_at = now() - interval '61 minutes' WHERE id = {id}"
    )
    .update()
    .await?;
    let github = github();
    assert_eq!(app::domain::processing::sweep().await?.expired, 1);

    let sent = github.sent();
    let check = sent.iter().rev().find(|r| r.url().contains("/check-runs")).expect("a check run");
    let check: serde_json::Value = check.json().unwrap();
    assert_eq!(check["status"], "completed");
    assert_eq!(check["conclusion"], "timed_out", "{check}");
    assert_eq!(check["output"]["title"], "Timed out: no uploads for 60 minutes");
    let summary = check["output"]["summary"].as_str().unwrap();
    assert!(summary.contains("[The CI job that sent it](https://github.com/acme/web/actions/runs/9)"), "{summary}");
    assert!(summary.contains("**Error:** Timed out: no uploads for 60 minutes, so VisualCI closed"), "{summary}");
    // GitLab has no timed_out: its nearest status
    let as_check = app::forge::report::Check {
        name: "VisualCI".into(),
        head_sha: "abc123".into(),
        status: "completed".into(),
        conclusion: Some("timed_out".into()),
        details_url: String::new(),
        title: String::new(),
        summary: String::new(),
    };
    assert_eq!(app::forge::report::status_state(&as_check), "failed");
    Ok(())
}

/// A comment the forge took whose row wasn't saved (the insert failed after the post) is found on the pull request
/// and edited by the retry, not posted a second time. A person's comment quoting the marker isn't taken for it.
#[laravel::test(app = github_app)]
async fn a_retry_edits_the_comment_already_posted(_app: Application) -> laravel::Result<()> {
    let build = linked_build(counts(1, 2)).await?;
    let marker = app::forge::pr_comment::MARKER;
    let github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/check-runs", json!({ "id": 900 }))
        .with(
            "api.github.com/repositories/42/issues/5/comments?*",
            json!([
                { "id": 600, "body": format!("{marker} quoted"), "user": { "type": "User" } },
                { "id": 701, "body": format!("{marker}\n### VisualCI"), "user": { "type": "Bot" } },
            ]),
        )
        .with("api.github.com/repositories/42/issues/comments/701", json!({ "id": 701 }))
        .with("api.github.com/repositories/42/issues/5/comments", json!({ "id": 702 }));
    BuildChanged { build_id: build.id }.dispatch().await?;

    let sent = github.sent();
    assert!(sent.iter().any(|r| r.method() == "PATCH" && r.url().ends_with("/issues/comments/701")), "edited");
    assert!(!sent.iter().any(|r| r.method() == "POST" && r.url().contains("/comments")), "no second comment");
    let id: Option<String> =
        db::query!("SELECT forge_comment_id FROM pr_comments WHERE pr_number = 5").scalar().await?;
    assert_eq!(id.as_deref(), Some("701"));
    Ok(())
}

/// The forge's rate limit is a wait, not missing permission: the jobs release themselves until it resets.
#[laravel::test(app = github_app)]
async fn a_rate_limit_is_waited_out(_app: Application) -> laravel::Result<()> {
    use app::forge::outbound::Reply;
    use app::forge::report::rate_limit_wait;
    let reply = |status: u16, headers: &[(&'static str, String)], body: &str| {
        let mut map = laravel::http::client::reqwest::header::HeaderMap::new();
        for (k, v) in headers {
            map.insert(*k, v.parse().unwrap());
        }
        Reply { status, headers: map, body: body.to_string() }
    };
    let reset = (laravel::now().timestamp().as_second() + 120).to_string();
    let primary = reply(403, &[("x-ratelimit-remaining", "0".into()), ("x-ratelimit-reset", reset)], "{}");
    let wait = rate_limit_wait(&primary).expect("the primary limit").as_secs();
    assert!((115..=120).contains(&wait), "{wait}");
    let secondary =
        reply(403, &[("retry-after", "30".into())], r#"{"message":"You have exceeded a secondary rate limit"}"#);
    assert_eq!(rate_limit_wait(&secondary).map(|d| d.as_secs()), Some(30));
    assert_eq!(rate_limit_wait(&reply(429, &[], "")).map(|d| d.as_secs()), Some(60));
    let forbidden = reply(403, &[], r#"{"message":"Resource not accessible by integration"}"#);
    assert_eq!(rate_limit_wait(&forbidden), None, "missing permission isn't a rate limit");

    // The jobs don't fail on it
    let build = linked_build(counts(1, 2)).await?;
    let _github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/check-runs", client::response().status(429).header("retry-after", "5"))
        .with("api.github.com/repositories/42/issues/5/comments*", client::response().status(429));
    BuildChanged { build_id: build.id }.dispatch().await?;
    let comments: Option<i64> = db::query!("SELECT count(*) FROM pr_comments").scalar().await?;
    assert_eq!(comments, Some(0));
    Ok(())
}

#[test]
fn the_comments_hash_leaves_out_its_images_signatures() {
    use app::forge::pr_comment::body_hash;
    let a = "![after](https://blobs.example/ab12?X-Amz-Signature=one&X-Amz-Date=1) [Review](https://app.example/b/1)";
    let b = "![after](https://blobs.example/ab12?X-Amz-Signature=two&X-Amz-Date=2) [Review](https://app.example/b/1)";
    assert_eq!(body_hash(a), body_hash(b));
    assert_ne!(body_hash(a), body_hash(&a.replace("ab12", "cd34")), "another image is another body");
}

/// A check or comment the forge kept refusing until it used up its retries shows on /status (and the metrics), so it
/// alerts instead of leaving a pull request waiting for a check that never comes (3 Dec 2026). /status counts the
/// failures still in failed_jobs, however old: retrying or forgetting the job clears it, and nothing else does
/// (5 Dec 2026: a time window kept the check red for a failure already dealt with).
#[laravel::test]
async fn refused_checks_show_on_the_status(app: Application) -> laravel::Result<()> {
    assert_eq!(app.get("/status").await.json()["forge_posts_failed"], 0);
    let job = laravel::str::uuid7().to_string();
    let payload = r#"{"displayName":"forge.check","data":{"build_id":91}}"#;
    db::query!(
        "INSERT INTO failed_jobs (job_id, connection, queue, payload, error, failed_at) \
         VALUES ({job}, 'database', 'default', {payload}, 'GitHub check run: HTTP 422', now() - interval '3 days')"
    )
    .update()
    .await?;
    let status = app.get("/status").await.json().clone();
    assert_eq!(status["forge_posts_failed"], 1, "an old failure nobody dealt with still shows: {status}");
    assert_eq!(status["forge_posts_retrying"], 0, "{status}");

    db::query!("DELETE FROM failed_jobs WHERE job_id = {job}").update().await?;
    assert_eq!(app.get("/status").await.json()["forge_posts_failed"], 0, "retried or forgotten, it clears");
    Ok(())
}

/// Deleting a project posts the newest check of each open pull request again as neutral, "Project deleted", even a
/// strict project's failure (a pull request that requires the check could never merge otherwise), and edits its
/// comment to say the project was deleted. An older commit's completed check stays as it was.
#[laravel::test(app = github_app)]
async fn deleting_a_project_clears_its_pull_requests_check_and_edits_its_comment(
    _app: Application,
) -> laravel::Result<()> {
    let older = linked_build(counts(1, 2)).await?;
    let first = github();
    BuildChanged { build_id: older.id }.dispatch().await?;
    drop(first);
    let project_id = older.project_id;
    db::query!("UPDATE projects SET ci_mode = 'strict' WHERE id = {project_id}").update().await?;
    let newest = pull_request_build(project_id, 2, "def456", counts(1, 2)).await?;
    let newest_id = newest.id;
    db::query!("UPDATE builds SET forge_check_id = '901' WHERE id = {newest_id}").update().await?;
    let project = app::models::Project::find_or_fail(project_id).await?;
    assert_eq!(check_state(&newest, &project, None).1.as_deref(), Some("failure"), "strict: a failure while live");

    let github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/check-runs/*", json!({ "id": 901 }))
        .with("api.github.com/repositories/42/issues/comments/700", json!({ "id": 700 }))
        .with("api.github.com/repositories/42/issues/5/comments*", json!([]));
    let admin =
        create!(User { pid: laravel::str::uuid7(), name: "Admin", email: "admin@example.com", staff: false }).await?;
    app::domain::project_deletion::delete(&project, &admin).await?;

    let sent = github.sent();
    let checks: Vec<_> = sent.iter().filter(|r| r.url().contains("/check-runs")).collect();
    assert_eq!(
        checks.len(),
        1,
        "only the pull request's newest check: {:?}",
        checks.iter().map(|r| r.url()).collect::<Vec<_>>()
    );
    assert!(checks[0].url().ends_with("/check-runs/901"), "{}", checks[0].url());
    let check: serde_json::Value = checks[0].json().unwrap();
    assert_eq!((check["status"].as_str(), check["conclusion"].as_str()), (Some("completed"), Some("neutral")));
    assert_eq!(check["output"]["title"], "Project deleted");

    let comment = sent
        .iter()
        .find(|r| r.method() == "PATCH" && r.url().ends_with("/issues/comments/700"))
        .expect("the comment edited");
    let body: serde_json::Value = comment.json().unwrap();
    let body = body["body"].as_str().unwrap();
    assert!(body.contains("**acme/web** was deleted on VisualCI"), "{body}");
    assert!(!body.contains("waiting for review"), "{body}");
    assert!(!sent.iter().any(|r| r.method() == "POST" && r.url().contains("/comments")), "no new comment");
    Ok(())
}

/// A deleted project's pull request without a comment gets none.
#[laravel::test(app = github_app)]
async fn a_deleted_projects_pull_request_without_a_comment_gets_none(_app: Application) -> laravel::Result<()> {
    let build = linked_build(counts(1, 2)).await?;
    let project_id = build.project_id;
    db::query!("UPDATE projects SET deleted_at = now() WHERE id = {project_id}").update().await?;
    let github = github();
    app::forge::pr_comment::PostPrComment { build_id: build.id }.dispatch().await?;
    assert!(!github.sent().iter().any(|r| r.url().contains("/comments")), "no comment");
    Ok(())
}

/// Waiting for another post or the forge's rate limit releases the jobs, and a busy pull request (a build per suite,
/// each posting) used up five runs that way before its comment could post (VISUALCI-PROD-SERVER-4): a time window
/// bounds the retries instead, and errors still end them after five.
#[test]
fn waiting_doesnt_use_up_the_forge_jobs_tries() {
    use laravel::queue::Job;
    for options in [app::forge::pr_comment::PostPrComment::options(), app::forge::checks::ReportCheck::options()] {
        assert!(options.retry_for.is_some(), "a window, not a count of runs");
        assert_eq!(options.max_errors, Some(5));
    }
}

/// A pull request that can't take the comment (gone, or its conversation locked) fails the job at once, saying why,
/// rather than five times over.
#[laravel::test(app = github_app)]
async fn a_comment_the_pull_request_cant_take_fails_once(_app: Application) -> laravel::Result<()> {
    assert!(app::forge::pr_comment::hopeless(422) && app::forge::pr_comment::hopeless(404));
    assert!(!app::forge::pr_comment::hopeless(500) && !app::forge::pr_comment::hopeless(502));
    let build = linked_build(counts(1, 2)).await?;
    let github = client::fake()
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/repositories/42/issues/5/comments?*", json!([]))
        .with(
            "api.github.com/repositories/42/issues/5/comments",
            client::response()
                .status(422)
                .json(json!({ "message": "Unable to create comment because issue is locked." })),
        );
    let posted = app::forge::pr_comment::PostPrComment { build_id: build.id }.dispatch().await;

    let error = format!("{:#}", posted.expect_err("the job fails"));
    assert!(error.contains("won't post on a retry") && error.contains("issue is locked"), "{error}");
    let posts = github.sent().iter().filter(|r| r.method() == "POST" && r.url().contains("/comments")).count();
    assert_eq!(posts, 1, "tried once");
    Ok(())
}

/// A workflow that runs on both push and pull_request: the push's build compares the snapshots, and the pull request's
/// build of the same commit, sent the same ones, follows it (`reruns::follow`: covered by it, nothing of its own). The
/// pull request still gets its comment, showing and linking to the push's build: the one with the changes.
#[laravel::test(app = github_app)]
async fn a_pull_request_build_that_follows_the_push_build_gets_its_comment(_app: Application) -> laravel::Result<()> {
    let push = linked_build(counts(1, 2)).await?;
    let (push_id, project_id) = (push.id, push.project_id);
    db::query!("UPDATE builds SET pr_number = NULL, branch = 'feature' WHERE id = {push_id}").update().await?;
    let follower = pull_request_build(project_id, 2, "abc123", counts(0, 0)).await?;
    let follower_id = follower.id;
    db::query!("UPDATE builds SET covered_by_build_id = {push_id} WHERE id = {follower_id}").update().await?;
    let github = github();
    BuildChanged { build_id: follower_id }.dispatch().await?;

    let sent = github.sent();
    let comment = sent.iter().find(|r| r.url().ends_with("/issues/5/comments")).expect("a comment");
    let body: serde_json::Value = comment.json().unwrap();
    let body = body["body"].as_str().unwrap();
    assert!(body.contains("· 1 changed, 2 unchanged · waiting for review"), "the push build's result: {body}");
    assert!(body.contains("/builds/1)"), "links to the push build: {body}");
    assert!(!body.contains("/builds/2)"), "not to the empty one: {body}");
    Ok(())
}
