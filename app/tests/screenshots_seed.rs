//! `screenshots:seed` (the CI visual job's dataset): organizations on the two plans (a newcomer's, and one out of
//! credits), five projects, builds that cover every kind of change, and ids and timestamps fixed so every run gives the
//! same pixels.

use app::models::{Build, Organization, Snapshot};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_screenshots_dataset_is_seeded_the_same_every_time(_app: Application) -> laravel::Result<()> {
    Box::pin(seeded()).await
}

async fn seeded() -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    app::domain::demo::screenshots_seed(&store, "1").await?;

    let plans: Vec<(String, String)> = Organization::query()
        .order_by(Organization::id.asc())
        .get()
        .await?
        .into_iter()
        .map(|o| (o.slug, o.plan))
        .collect();
    assert_eq!(
        plans,
        [
            ("acme".to_string(), "team".to_string()),
            ("side-project".to_string(), "free".to_string()),
            ("katherine".to_string(), "free".to_string()),
            ("studio".to_string(), "team".to_string()),
            ("orbit".to_string(), "free".to_string()),
            ("dorothy".to_string(), "free".to_string()),
            ("parsekit".to_string(), "free".to_string()),
            ("openmaps".to_string(), "free".to_string()),
            ("northwind".to_string(), "free".to_string()),
            ("maplab".to_string(), "free".to_string()),
            ("nebula".to_string(), "free".to_string()),
            ("relay".to_string(), "free".to_string()),
            ("lumen".to_string(), "free".to_string()),
            ("kestrel".to_string(), "free".to_string()),
            ("almanac".to_string(), "free".to_string()),
            ("spanning".to_string(), "free".to_string())
        ]
    );
    // Almanac's pull request sets pages: "1,last". The statement's page 3 isn't compared beside its changed first page
    // (app/snapshot/not-compared), and the annual report, which differs only on page 3, is unchanged
    // (app/build/not-compared)
    let rows = db::query!(
        "SELECT s.name, s.state, string_agg(sp.state, ',' ORDER BY sp.position) AS pages FROM snapshots s \
         JOIN builds b ON b.id = s.build_id JOIN projects p ON p.id = b.project_id \
         JOIN organizations o ON o.id = p.organization_id JOIN snapshot_pages sp ON sp.snapshot_id = s.id \
         WHERE o.slug = 'almanac' AND b.branch = 'summary-pages' GROUP BY s.name, s.state ORDER BY s.name"
    )
    .select()
    .await?;
    let states: Vec<(String, String, String)> = rows
        .iter()
        .map(|r| Ok((r.try_get("name")?, r.try_get("state")?, r.try_get("pages")?)))
        .collect::<laravel::Result<_>>()?;
    assert_eq!(
        states,
        [
            (
                "annual-report.pdf".into(),
                "unchanged".into(),
                "unchanged,unchanged,not_compared,unchanged,unchanged".into()
            ),
            ("statement.pdf".into(), "changed".into(), "changed,unchanged,not_compared,unchanged,unchanged".into()),
            ("visualci.yml".into(), "changed".into(), "changed".into()),
        ]
    );
    // Lumen's pull request: the footer change on four docs pages is one group, the changelog's own change apart
    // (app/build/change-group, sc-12357)
    let lumen = Organization::query().filter(Organization::slug.eq("lumen")).first().await?.expect("lumen");
    let lumen_id = lumen.id;
    let pr: Option<i64> = db::query!(
        "SELECT b.id FROM builds b JOIN projects p ON p.id = b.project_id \
         WHERE p.organization_id = {lumen_id} AND b.branch = 'new-footer'"
    )
    .scalar()
    .await?;
    let groups = app::domain::change_groups::of_build(pr.expect("the pull request's build")).await?;
    let names: Vec<Vec<String>> = groups.groups.iter().map(|g| g.names.clone()).collect();
    assert_eq!(names, [["docs/api", "docs/configuration", "docs/getting-started", "docs/install"]]);
    // Studio has no pack credits and a month's 1,000,000 used, dated in the screenshots' month (their clock, 20 November):
    // its billing page shows the out-of-credits notice (app/billing/out-of-credits).
    let studio = Organization::query().filter(Organization::slug.eq("studio")).first().await?.expect("studio");
    let studio_id = studio.id;
    let used: Option<i64> = db::query!(
        "SELECT (-SUM(amount))::BIGINT FROM credit_transactions WHERE organization_id = {studio_id} \
           AND created_at >= timestamptz '2026-11-01 00:00:00+00' AND created_at < timestamptz '2026-11-20 00:00:00+00'"
    )
    .scalar()
    .await?;
    assert_eq!((studio.plan.as_str(), studio.credits_balance, used), ("team", 0, Some(1_000_000)));
    // The fork that lost the open source pool: its notice, as the check writes it (sc-12057)
    let maplab = Organization::query().filter(Organization::slug.eq("maplab")).first().await?.expect("maplab");
    assert_eq!(
        maplab.billing_problem.as_deref(),
        Some(
            "l7 is no longer an open source project: antvis/L7 is MIT, but this fork's v3 branch has no licence file. \
             Add antvis/L7's licence file to v3. Its builds use the plan's credits from now on."
        )
    );
    // The newcomer's organization: the App installed, no project, the survey waiting (app/org/newcomer)
    let katherine = Organization::query().filter(Organization::slug.eq("katherine")).first().await?.expect("katherine");
    let setup = app::auth::setup::state(katherine.id, None).await?;
    assert_eq!(setup["steps"][0]["key"], "install_github_app");
    assert_eq!(setup["steps"][0]["done"], true, "{setup}");
    // Side project's billing page shows a credit override (an open source sponsorship).
    let side = Organization::query().filter(Organization::slug.eq("side-project")).first().await?.expect("side");
    let ov = app::domain::credit_overrides::of(side.id).await?.expect("the seeded override");
    assert_eq!(
        (ov.credits, ov.until.map(|d| d.to_string()), ov.label.as_str()),
        (3_000_000, Some("2027-06-01".into()), "Open source sponsorship")
    );
    // Review reminders' two states (app/project/settings/review-reminders-slack and -off): Invoices posts to Slack, its
    // webhook shown by its last four characters with a post five minutes before the screenshots' clock; the marketing
    // site has them off.
    let acme_id = Organization::query().filter(Organization::slug.eq("acme")).first().await?.expect("acme").id;
    let project = |slug: &'static str| async move {
        let p = app::models::Project::query()
            .filter(app::models::Project::organization_id.eq(acme_id) & app::models::Project::slug.eq(slug))
            .first()
            .await?
            .expect("a seeded project");
        serde_json::to_value(app::domain::projects::Settings::of(&p).await?).map_err(laravel::Error::from)
    };
    let invoices = project("invoices").await?;
    assert_eq!(invoices["review_reminders"], true);
    assert_eq!(invoices["slack_webhook"]["url_ends_with"], "abcd", "{invoices}");
    assert_eq!(invoices["slack_webhook"]["last_delivery"]["state"], "sent");
    assert_eq!(invoices["slack_webhook"]["last_delivery"]["sent_at"], "2026-11-20T14:55:00Z");
    let site = project("site").await?;
    assert_eq!(
        (&site["review_reminders"], &site["slack_webhook"]),
        (&serde_json::json!(false), &serde_json::Value::Null)
    );
    let builds = Build::query().order_by(Build::id.asc()).get().await?;
    assert!(builds.len() >= 7, "{} builds", builds.len());
    assert!(builds.iter().all(|b| b.state == "completed"), "every build concluded");
    // A suite skipped after a rebase (app/build/left-out): the branch's build before it has an unreviewed change, so
    // this one waits for a review and says why.
    let mut rebased = builds.iter().filter(|b| b.branch == "pricing-copy");
    let (before, after) = (rebased.next().expect("pricing-copy's first build"), rebased.next().expect("its second"));
    assert_eq!(before.review_state, "pending", "the build before the rebase has a change to review");
    assert_eq!((after.review_state.as_str(), after.conclusion.as_deref()), ("pending", Some("changes")));
    let held = app::domain::reruns::Held::LeftOut { number: before.number, changes: Some(1) };
    assert!(after.warnings.to_string().contains(&held.warning()), "{}", after.warnings);
    // The blog's build: its gallery publishes `home`, which no gallery entry titles (app/build/gallery-untitled).
    let blog =
        builds.iter().find(|b| b.commit_sha == "1111111111111111111111111111111111111111").expect("the blog's build");
    let untitled = visualci_core::gallery_entries::untitled_warning(&["home"]).expect("a warning for one");
    assert!(blog.warnings.to_string().contains(&untitled), "{}", blog.warnings);
    // The marketing site's pull request #12: its landing page changed where it shows the dashboard (waiting on it), and its new
    // pricing page is added; both draw their sources (app/snapshot/derived-changed, -added).
    let derived: Option<String> = db::query!(
        "SELECT string_agg(s.name || ' ' || s.state || ' ' || jsonb_exists(s.meta, 'derived_rects'), ',' \
           ORDER BY s.name) FROM snapshots s JOIN builds b ON b.id = s.build_id \
         WHERE b.pr_number = 12 AND s.name LIKE 'site/%'"
    )
    .scalar()
    .await?;
    assert_eq!(derived.as_deref(), Some("site/landing changed true,site/pricing added true"));
    // Its getting-started guide gained a callout that moves the rest down 20 px, and a reworded line: one moved block,
    // with only the reworded line boxed (app/snapshot/moved-block).
    let guide: Option<String> = db::query!(
        "SELECT d.result::text FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id \
         JOIN builds b ON b.id = s.build_id JOIN diffs d ON d.id = p.diff_id \
         WHERE b.pr_number = 12 AND s.name = 'docs/getting-started'"
    )
    .scalar()
    .await?;
    let guide: visualci_core::diff::DiffResult = serde_json::from_str(&guide.expect("the guide's diff"))?;
    assert_eq!(guide.moved.iter().map(|m| m.dy).collect::<Vec<_>>(), [20], "{:?}", guide.moved);
    let block = guide.moved[0];
    let inside = |r: &visualci_core::diff::Region| r.y >= block.y && r.y + r.height <= block.y + block.height;
    assert!(guide.regions.iter().any(inside), "the reworded line is boxed inside the block: {:?}", guide.regions);
    // Its press kit's real PDF pages moved by a fraction of a pixel: one block each, found by its ink, with only what
    // changed boxed (app/snapshot/moved-pdf, app/snapshot/moved-pdf-changed, sc-12478).
    for (name, dy) in [("press/feature-sheet.pdf", -23), ("press/fact-sheet.pdf", 61)] {
        let page: Option<String> = db::query!(
            "SELECT d.result::text FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id \
             JOIN builds b ON b.id = s.build_id JOIN diffs d ON d.id = p.diff_id \
             WHERE b.pr_number = 12 AND s.name = {name}"
        )
        .scalar()
        .await?;
        let page: visualci_core::diff::DiffResult = serde_json::from_str(&page.expect("the page's diff"))?;
        assert_eq!(page.moved.iter().map(|m| m.dy).collect::<Vec<_>>(), [dy], "{name}: {:?}", page.moved);
        assert!(page.moved[0].fraction.is_some(), "{name}: {:?}", page.moved);
        assert!(page.regions.iter().all(|r| r.y < page.moved[0].y), "{name}: only above the block: {:?}", page.regions);
    }
    // Its FAQ's two answer panels went a shade lighter, under the 0.1 threshold at every pixel: two faint areas, counted
    // (app/snapshot/faint-area).
    let faq: Option<String> = db::query!(
        "SELECT s.state || ' ' || d.result::text FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id \
         JOIN builds b ON b.id = s.build_id JOIN diffs d ON d.id = p.diff_id \
         WHERE b.pr_number = 12 AND s.name = 'docs/faq'"
    )
    .scalar()
    .await?;
    let faq = faq.expect("the FAQ's diff");
    let (state, faq) = faq.split_once(' ').expect("state and diff");
    let faq: visualci_core::diff::DiffResult = serde_json::from_str(faq)?;
    assert_eq!((state, faq.faint.len()), ("changed", 2), "{faq:?}");
    // The invoices' second build has a PDF that was never uploaded.
    let failed =
        Snapshot::query().filter(Snapshot::name.eq("invoice_long.pdf")).first().await?.expect("the missing pdf");
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.error.as_deref(), Some("the PDF was never uploaded"), "the wording for a document");
    // The other invoice moved from Letter to A4 in that build: a page whose size changed, with no boxes.
    let resized: Option<String> = db::query!(
        "SELECT d.result::text FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id \
         JOIN diffs d ON d.id = p.diff_id WHERE s.name = 'invoice_typical.pdf' AND p.state = 'changed'"
    )
    .scalar()
    .await?;
    let resized: visualci_core::diff::DiffResult =
        serde_json::from_str(&resized.expect("the resized invoice's diff")).expect("a diff result");
    assert!(resized.size_changed && resized.regions.is_empty(), "{resized:?}");
    // The web app's receipt prints a later time in build 3, on its second page: a change only in the text its rule
    // masks, with the hint the screenshots open. Its first page is the totals' change, the one the PDF shot shows.
    let masked: i64 = db::query!(
        "SELECT COUNT(*) FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id \
         WHERE s.name = 'receipt.pdf' AND p.state = 'masked' AND p.head_index = 1"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(masked, 1, "receipt.pdf's second page in build 3");
    // Its pricing page changes 37 pixels, within the project's 200px tolerance: the snapshot page's "37 px of 200".
    let tolerated: Option<String> = db::query!(
        "SELECT string_agg(s.state || ' ' || d.changed_pixels, ',') FROM snapshot_pages p \
         JOIN snapshots s ON s.id = p.snapshot_id JOIN diffs d ON d.id = p.diff_id \
         WHERE s.name = 'pricing/1440-light' AND p.state = 'within_tolerance'"
    )
    .scalar()
    .await?;
    assert_eq!(tolerated.as_deref(), Some("unchanged 37"), "pricing/1440-light in build 3");
    // The web app's merge queue build (6) waits on #41's settings page, which main changed after #41's build 4: the
    // snapshot page's not-carried notice the screenshots show.
    let queue =
        builds.iter().find(|b| b.branch.starts_with("gh-readonly-queue/main/pr-41-")).expect("#41's queue build");
    assert_eq!((queue.number, queue.review_state.as_str()), (6, "pending"));
    let hints = app::domain::not_carried::of_build(queue).await?;
    let labels: Vec<&str> = hints.values().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["PR #41's approval didn't carry over: main changed this after build #4"]);
    // Every build is before the screenshots' clock (`VISUALCI_NOW`, 15:00 on 20 November), so none reads "in 3 hours"
    let future: i64 = db::query!("SELECT COUNT(*) FROM builds WHERE created_at > timestamptz '2026-11-20 15:00:00+00'")
        .scalar()
        .await?
        .unwrap_or(0);
    assert_eq!(future, 0, "a seeded build is after the screenshots' clock");
    // …and nothing else: no other pull request's approved page is #41's page too
    let elsewhere = app::domain::baselines::approved_elsewhere(queue.id).await?;
    assert!(elsewhere.is_empty(), "build 6 shows only the not-carried notice");
    // acme/web's settings list one page also accepted and one diff always ignored (sc-11441).
    let exceptions: (Option<String>, Option<String>) = (
        db::query!("SELECT name FROM variants").scalar().await?,
        db::query!("SELECT name FROM ignored_changes").scalar().await?,
    );
    assert_eq!(exceptions, (Some("dashboard/1440-light".into()), Some("receipt.pdf".into())));
    // The ignored receipt change is a PDF's page 1: the settings list names its page (`document`), so it doesn't read
    // as the whole file ignored.
    let web = builds.iter().find(|b| b.branch == "receipt-totals").expect("a web build").project_id;
    let listed = app::domain::page_exceptions::list(web, None).await?;
    let ignored = &listed["ignored"][0];
    assert_eq!((&ignored["page"], &ignored["document"]), (&serde_json::json!(1), &serde_json::json!(true)));
    // A build whose CI runner moved to a newer Ubuntu than its baseline's says so (`domain::runner_os`)
    let upgraded = builds.iter().find(|b| b.branch == "runner-upgrade").expect("the runner-upgrade build");
    assert!(upgraded.warnings.to_string().contains("ubuntu22 → ubuntu24"), "{}", upgraded.warnings);
    // An OS upgrade's build: the whole suite, a few screens changed, nothing removed or added
    let upgrade_states: Vec<String> = Snapshot::query()
        .filter(Snapshot::build_id.eq(upgraded.id))
        .get()
        .await?
        .into_iter()
        .map(|s| format!("{} {}", s.name, s.state))
        .collect();
    let count = |state: &str| upgrade_states.iter().filter(|s| s.ends_with(&format!(" {state}"))).count();
    assert_eq!((count("changed"), count("removed"), count("added")), (4, 0, 0), "{upgrade_states:?}");
    // A later build's receipt changes its totals the same way, so its page 1 matches that ignored change (#563).
    let later = builds.iter().find(|b| b.branch == "receipt-totals").expect("the receipt-totals build");
    let receipt = Snapshot::query()
        .filter(Snapshot::build_id.eq(later.id) & Snapshot::name.eq("receipt.pdf"))
        .first()
        .await?
        .expect("its receipt");
    let ignored: Vec<Option<i32>> = app::models::SnapshotPage::query()
        .filter(app::models::SnapshotPage::snapshot_id.eq(receipt.id) & app::models::SnapshotPage::state.eq("ignored"))
        .get()
        .await?
        .into_iter()
        .map(|p| p.head_index)
        .collect();
    assert_eq!(ignored, [Some(0)], "page 1 (the totals) is ignored");
    // Its branch has one open review note, on the build: the build page shows it, with "Resolve and approve".
    let notes = app::domain::comments::open_on_build(later.project_id, &later.branch).await?;
    assert_eq!((notes.len(), notes[0].build_id), (1, Some(later.id)), "one build-level thread");
    assert_eq!(later.review_state, "pending", "it waits for that review");
    // The web app's next queue group (#43 then #44) settles its settings page by composition: build 10's page says so.
    let composed =
        builds.iter().find(|b| b.branch.starts_with("gh-readonly-queue/main/pr-44-")).expect("#44's queue build");
    assert_eq!((composed.number, composed.review_state.as_str()), (10, "approved"));
    let settings = Snapshot::query()
        .filter(Snapshot::build_id.eq(composed.id) & Snapshot::name.eq("settings/1440-light"))
        .first()
        .await?
        .expect("the settings page");
    let label = app::domain::composition::of_snapshot(&settings).map(|c| c["label"].clone());
    assert_eq!(label, Some(serde_json::json!("Settled: made of PR #43's and PR #44's approved changes")));
    // #47's build, of a branch that left main before #46 merged, counts #46's two changes apart: already on main, and
    // approved as main's.
    let behind = builds.iter().find(|b| b.branch == "cli-help").expect("#47's build");
    let line = app::domain::on_main::summary(behind).await?;
    let main = builds.iter().filter(|b| b.branch == "main").map(|b| b.number).max().expect("main's builds");
    let want = format!("2 of these changes are already on main (build #{main}), approved there.");
    assert_eq!((behind.number, line), (14, Some(want)));
    // #48's, with no change of its own, concludes approved: every change is main's
    let all = builds.iter().find(|b| b.branch == "footer-links").expect("#48's build");
    let line = app::domain::on_main::summary(all).await?;
    let want = format!("These 2 changes are already on main (build #{main}), approved there.");
    assert_eq!((all.review_state.as_str(), line), ("approved", Some(want)));
    // Fixed ids and prefixes. An organization's and a project's pid come from their slugs, never their row ids, so a
    // seed added for one screenshot leaves the UUIDs other screenshots show (a Codeberg webhook's URL) as they were.
    let mismatched: i64 =
        db::query!("SELECT COUNT(*) FROM organizations WHERE pid <> md5('organizations:' || slug)::uuid")
            .scalar()
            .await?
            .unwrap_or(1);
    assert_eq!(mismatched, 0, "every organization's pid comes from its slug");
    // nebula/comet's, which the Codeberg webhook shots show
    let pinned: Option<bool> = db::query!(
        "SELECT p.pid = md5('projects:nebula/comet')::uuid FROM projects p JOIN organizations o ON o.id = p.organization_id \
         WHERE o.slug = 'nebula' AND p.slug = 'comet'"
    )
    .scalar()
    .await?;
    assert_eq!(pinned, Some(true), "nebula/comet's pid comes from its slugs");
    // Relay's lost links each link to their fix (app/project/link-lost/*): GitHub's to the installation, still there
    for (slug, url) in [
        ("beacon", "https://github.com/organizations/relay/settings/installations/4"),
        ("signal", "https://codeberg.org/relay/signal/settings/collaboration"),
    ] {
        let id: Option<i64> = db::query!(
            "SELECT p.id FROM projects p JOIN organizations o ON o.id = p.organization_id \
             WHERE o.slug = 'relay' AND p.slug = {slug}"
        )
        .scalar()
        .await?;
        let project = app::models::Project::find(id.expect(slug)).await?.expect(slug);
        let fix = app::forge::link_lost::fix(&project).await?.map(|f| f.url);
        assert_eq!(fix.as_deref(), Some(url), "relay/{slug}'s fix");
    }
    let prefix: String = db::query!("SELECT token_prefix FROM user_tokens LIMIT 1").scalar().await?.unwrap();
    assert!(prefix.starts_with("vcu_") && prefix.len() == 10, "{prefix}");
    // The history pages' shots (app/snapshot/history/*): signup's many steps, each kind of decision among them;
    // checkout added once; invoice_long.pdf, which only ever failed, none
    let kinds = |steps: &[app::domain::snapshot_history::Step]| -> Vec<String> {
        steps
            .iter()
            .map(|s| s.decided.as_ref().map_or("none".into(), |d| serde_json::to_value(d).unwrap()["kind"].to_string()))
            .collect()
    };
    let signup = history_of("web", "signup-button", "signup/1440-light").await?;
    assert!(signup.len() >= 8, "{} steps", signup.len());
    for kind in ["\"review\"", "\"inherited\"", "\"automatic\"", "\"rejection_carried\""] {
        assert!(kinds(&signup).iter().any(|k| k == kind), "signup's history has a {kind} step: {:?}", kinds(&signup));
    }
    assert_eq!(history_of("web", "checkout-redesign", "checkout/1440-light").await?.len(), 1);
    assert_eq!(history_of("invoices", "main", "invoice_long.pdf").await?.len(), 0);
    // A second run refuses: it needs an empty database.
    assert!(app::domain::demo::screenshots_seed(&store, "1").await.is_err());
    Ok(())
}

/// The history of an acme snapshot, read from the newest build of `branch` that has it.
async fn history_of(
    project: &str,
    branch: &str,
    name: &str,
) -> laravel::Result<Vec<app::domain::snapshot_history::Step>> {
    let id: Option<i64> = db::query!(
        "SELECT b.id FROM builds b JOIN snapshots s ON s.build_id = b.id JOIN projects p ON p.id = b.project_id \
         JOIN organizations o ON o.id = p.organization_id \
         WHERE o.slug = 'acme' AND p.slug = {project} AND b.branch = {branch} AND s.name = {name} \
         ORDER BY b.number DESC LIMIT 1"
    )
    .scalar()
    .await?;
    let build = Build::find_or_fail(id.unwrap_or_else(|| panic!("no {branch} build of {project} with {name}"))).await?;
    let snapshot = Snapshot::query()
        .filter(Snapshot::build_id.eq(build.id))
        .filter(Snapshot::name.eq(name))
        .first()
        .await?
        .unwrap();
    Ok(app::domain::snapshot_history::of(&snapshot, &build).await?.0)
}

/// A new seed that reuses another seed's email address, organization slug or login fails the seed run with the
/// database's unique-key error, which doesn't say which seeds clashed (12 Dec 2026: twice in one change). Read the
/// seeds' sources instead and name both files: no database, so it fails in seconds.
#[test]
fn every_demo_seed_has_its_own_emails_organizations_and_logins() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/domain");
    let mut files = vec![dir.join("demo.rs")];
    let mut seeds: Vec<_> = std::fs::read_dir(dir.join("demo"))
        .expect("the demo seeds")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .collect();
    seeds.sort();
    files.extend(seeds);
    let mut seen: std::collections::HashMap<(&str, String), String> = std::collections::HashMap::new();
    let mut clashes = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).expect("a seed's source");
        let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        for (kind, value) in seeded_names(&text) {
            if let Some(first) = seen.insert((kind, value.clone()), name.clone()) {
                clashes.push(format!("the {kind} {value:?} is in {first} and {name}"));
            }
        }
    }
    assert!(
        clashes.is_empty(),
        "each demo seed needs its own: {}. Pick another (a new seed gets its own organization, app/src/domain/demo/AGENTS.md)",
        clashes.join("; ")
    );
    assert!(seen.len() > 20, "the scan found the seeds' names: {}", seen.len());
}

/// The email addresses (`"…@example.com"`), organization slugs (`seed_org("…"`) and logins (`seed_user`'s third
/// argument) a seed's source names.
fn seeded_names(text: &str) -> Vec<(&'static str, String)> {
    let mut names = Vec::new();
    for part in text.split('"').skip(1).step_by(2) {
        if part.ends_with("@example.com") && !part.contains(' ') {
            names.push(("email", part.to_string()));
        }
    }
    for line in text.lines() {
        if let Some(rest) = line.split("seed_org(\"").nth(1) {
            names.push(("organization", rest.split('"').next().unwrap_or_default().to_string()));
        }
        if let Some(rest) = line.split("seed_user(").nth(1)
            && let Some(login) =
                rest.split(',').nth(2).map(|l| l.trim().trim_end_matches(").await?").trim_end_matches(')'))
            && let Some(login) = login.strip_prefix('"').and_then(|l| l.strip_suffix('"'))
        {
            names.push(("login", login.to_string()));
        }
    }
    names
}
