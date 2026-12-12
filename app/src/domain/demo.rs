//! The public demo, visualci/demo (app.visualci.com/visualci/demo): its builds show every kind of change (screenshots, a
//! PDF page, JSON, HTML and text; added and removed snapshots), so a new person or agent sees a real review before
//! sending anything. Anyone can read it; nobody outside the demo organization can change it, and [`reset`] (the daily
//! `demo:reset`) rebuilds it from scratch, undoing anything that did.
//!
//! The builds go through the real pipeline (snapshot registration, finalizing, processing), so the demo shows what the
//! app produces. PDFs are the exception: their renders are recorded as done, with page images drawn here, since
//! drawing needs the render node. The demo isn't charged: builds are processed directly, not by the job that charges.

use laravel::db;
use laravel::model::create;

mod codeberg;
mod content;
mod derived;
mod gallery;
mod gitlab;
mod invoices;
mod left_out;
mod link_lost;
mod newcomer;
mod page_exceptions;
mod queue;
mod quotas;
mod rejected;
mod same_change;
mod setup;
mod spent;
mod unstable;

use content::*;

use super::build_settings::BuildSettings;
use super::builds::CreateParams;
use super::renders::RenderPage;
use super::snapshots::SnapshotParams;
use crate::models::{Build, Membership, Organization, Project, User};
use crate::storage::BlobStore;

/// The demo's organization and project: app.visualci.com/visualci/demo.
pub const ORG: &str = "visualci";
pub const PROJECT: &str = "demo";
/// The demo organization's only member, who approves one of its builds.
pub const OWNER_EMAIL: &str = "demo@visualci.com";

/// Rebuild the demo; returns how many builds it has.
///
/// # Errors
/// On a database or storage error, or when the `visualci` organization exists and isn't the demo's.
pub async fn reset(store: &BlobStore, renderer_version: &str) -> laravel::Result<usize> {
    let owner = match User::query().filter(User::email.eq(OWNER_EMAIL)).first().await? {
        Some(u) => u,
        None => {
            create!(User { pid: laravel::str::uuid7(), name: "VisualCI demo", email: OWNER_EMAIL, staff: false })
                .await?
        }
    };
    // The demo's own account isn't a sign-up: nobody is emailed about it, and /status doesn't wait for it.
    let owner_id = owner.id;
    db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {owner_id} AND signup_notified_at IS NULL")
        .update()
        .await?;
    let org = match Organization::query().filter(Organization::slug.eq(ORG)).first().await? {
        Some(org) => org,
        None => {
            let org = create!(Organization { pid: laravel::str::uuid7(), slug: ORG, name: "VisualCI" }).await?;
            create!(Membership { organization_id: org.id, user_id: owner_id, role: "admin", source: "created" })
                .await?;
            org
        }
    };
    let member = Membership::query()
        .filter(Membership::organization_id.eq(org.id) & Membership::user_id.eq(owner_id))
        .exists()
        .await?;
    if !member {
        return Err(laravel::Error::msg(format!("the {ORG} organization exists and isn't the demo's")));
    }
    let project =
        match Project::query().filter(Project::organization_id.eq(org.id) & Project::slug.eq(PROJECT)).first().await? {
            Some(p) => p,
            None => {
                create!(Project { pid: laravel::str::uuid7(), organization_id: org.id, slug: PROJECT, name: "Demo" })
                    .await?
            }
        };
    // Start over: the builds go, and their snapshots, pages and baselines with them.
    let project_id = project.id;
    db::query!("UPDATE projects SET public = true WHERE id = {project_id}").update().await?;
    // Its builds read groups from each other (`build_groups.source_build_id`, which has no ON DELETE so a held build is
    // never deleted from under a reader): every one goes, so their group rows go first, in the same transaction.
    db::transaction(async |_| {
        db::query!(
            "DELETE FROM build_groups WHERE build_id IN (SELECT id FROM builds WHERE project_id = {project_id}) \
               OR source_build_id IN (SELECT id FROM builds WHERE project_id = {project_id})"
        )
        .delete()
        .await?;
        db::query!("DELETE FROM builds WHERE project_id = {project_id}").delete().await
    })
    .await?;
    let project = Project::find_or_fail(project_id).await?;
    Seeder { store, renderer_version }.web_builds(&project, owner_id).await?;
    let builds: i64 =
        db::query!("SELECT COUNT(*) FROM builds WHERE project_id = {project_id}").scalar().await?.unwrap_or(0);
    Ok(usize::try_from(builds).unwrap_or_default())
}

/// The signed-in user in VisualCI's own screenshots (`scripts/screenshots`).
pub const SCREENSHOTS_EMAIL: &str = "ada@example.com";

/// Fill an empty database with the fixed dataset VisualCI's own screenshots are taken against (`scripts/screenshots`,
/// the CI's visual job): organizations on Team and Free (one out of credits), five projects, builds covering every kind
/// of change (the demo's web builds, invoices with a missing PDF, a blog), tokens and credit usage. Afterwards every
/// id the pages show (UUIDs, token prefixes) and every timestamp is fixed, so the same code gives the same pixels each
/// run.
///
/// A new seeded state adds only its own shots: put it in a project of its own, or where no count or list another shot
/// shows takes it in. One more build of acme/web changes the builds counts and lists, the landing page among them
/// (#676's one build changed 100 other shots, 9 Dec 2026). Find its page by branch (`buildOnBranch` in
/// `scripts/screenshots/pages.mjs`), not by number.
///
/// # Errors
/// When the database isn't empty, or on a database or storage error.
pub async fn screenshots_seed(store: &BlobStore, renderer_version: &str) -> laravel::Result<()> {
    if Organization::query().exists().await? {
        return Err(laravel::Error::msg("screenshots:seed needs an empty database (migrate:fresh first)"));
    }
    let ada = seed_user("Ada Lovelace", SCREENSHOTS_EMAIL, "ada").await?;
    let grace = seed_user("Grace Hopper", "grace@example.com", "grace").await?;

    // Acme: the Team plan, two projects, a teammate who follows GitHub.
    let acme = seed_org("acme", "Acme", ada.id).await?;
    let (acme_id, grace_id) = (acme.id, grace.id);
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, synced_at, created_at, updated_at) \
         VALUES ({acme_id}, {grace_id}, 'member', 'github', now(), now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "UPDATE organizations SET plan = 'team', stripe_customer_id = 'cus_seed', stripe_subscription_id = 'sub_seed', \
           credits_balance = 50000 WHERE id = {acme_id}"
    )
    .update()
    .await?;
    let web = seed_project(&acme, "web", "Web app").await?;
    let web_id = web.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', forge_installation = '1' \
         WHERE id = {web_id}"
    )
    .update()
    .await?;
    // The receipt's print time is masked (`pdf_text_patterns`): build 3 prints it later, a change only in the mask.
    let rules = serde_json::json!([{ "snapshots": "receipt.pdf", "pdf_text_patterns": [PRINT_TIME] }]);
    // Up to 200 changed pixels per page pass (`max_changed`): build 3's pricing page changes 37, within tolerance.
    db::query!("UPDATE projects SET ignore_rules = {rules}, max_changed = '200px' WHERE id = {web_id}")
        .update()
        .await?;
    let web = Project::find_or_fail(web_id).await?;
    let invoices = seed_project(&acme, "invoices", "Invoices").await?;
    seed_token("project_tokens", web.id, "GitHub Actions", "vci").await?;
    seed_token("project_tokens", invoices.id, "CircleCI", "vci").await?;
    seed_token("user_tokens", ada.id, "Claude Code", "vcu").await?;

    // Side project: the Free plan, one project, with its monthly credits raised by staff (a credit override) until a
    // date after the screenshots' clock (`VISUALCI_NOW`, 20 November 2026).
    let side = seed_org("side-project", "Side project", ada.id).await?;
    let side_id = side.id;
    db::query!(
        "INSERT INTO credit_overrides (organization_id, credits, until, label, reason) \
         VALUES ({side_id}, 3000000, '2027-06-01', 'Open source sponsorship', 'Screenshots: a seeded override')"
    )
    .insert()
    .await?;
    let blog = seed_project(&side, "blog", "Blog").await?;
    // Public, like the open source project it stands for: its Settings show the README badges (sc-8901)
    let blog_id = blog.id;
    db::query!("UPDATE projects SET public = true WHERE id = {blog_id}").update().await?;
    newcomer::seed().await?;
    spent::seed(grace.id).await?;
    setup::seed_repository_picker(ada.id, acme_id, side_id).await?;

    let seeder = Seeder { store, renderer_version };
    Box::pin(seeder.web_builds(&web, ada.id)).await?;
    Box::pin(seeder.queued_after_main_moved(&web, ada.id)).await?;
    page_exceptions::seed(web.id, ada.id).await?;
    setup::seed_webhook(web.id).await?;
    Box::pin(seeder.queued_composed(&web, ada.id)).await?;
    Box::pin(seeder.ignored_in_a_build(&web)).await?;
    page_exceptions::review_note(&web, ada.id).await?;
    Box::pin(seeder.already_on_main(&web, ada.id)).await?;
    Box::pin(seeder.rebased_after_a_change(&web)).await?;
    Box::pin(seeder.rejected(&web, ada.id)).await?;
    // Last of web's builds, so the others' numbers stay
    Box::pin(seeder.runner_os_changed(&web)).await?;
    Box::pin(seeder.invoice_builds(&invoices)).await?;
    Box::pin(seeder.blog_gallery(&blog)).await?;
    // Acme's marketing site, last so no other row's id moves: pictures of other snapshots (`demo::derived`)
    let site = seed_project(&acme, "site", "Marketing site").await?;
    Box::pin(seeder.derived_builds(&site, ada.id)).await?;
    // Orbit, GitLab's newcomer: after everything else, so no other row's id moves
    gitlab::seed().await?;
    // Each state of the two quotas, after everything else for the same reason
    quotas::seed().await?;
    setup::seed_review_reminders(invoices.id, site.id).await?;
    // Nebula, Codeberg's newcomer (sc-8518): last of all, so no other row's id moves
    codeberg::seed().await?;
    // Relay's lost links (sc-11971): after Nebula, so no other row's id moves
    link_lost::seed().await?;
    // From here on, each seed is for shots of its own: its builds' times come after the others' and never move them
    let spread_until: i64 = db::query!("SELECT COALESCE(MAX(id), 0) FROM builds").scalar().await?.unwrap_or(0);
    // Lumen's change groups (sc-12357), then Kestrel's unstable snapshots (sc-12728)
    Box::pin(seeder.same_change()).await?;
    Box::pin(seeder.unstable()).await?;
    fix_ids_and_times(spread_until).await
}

async fn seed_user(name: &str, email: &str, login: &str) -> laravel::Result<User> {
    let user = create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await?;
    let (id, forge_user_id) = (user.id, format!("{}", 1000 + user.id));
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'github', 'github.com', {forge_user_id}, {login}, now(), now())"
    )
    .insert()
    .await?;
    db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {id}").update().await?;
    Ok(user)
}

async fn seed_org(slug: &str, name: &str, admin: i64) -> laravel::Result<Organization> {
    let org = create!(Organization { pid: laravel::str::uuid7(), slug: slug, name: name }).await?;
    create!(Membership { organization_id: org.id, user_id: admin, role: "admin", source: "created" }).await?;
    Ok(org)
}

async fn seed_project(org: &Organization, slug: &str, name: &str) -> laravel::Result<Project> {
    create!(Project { pid: laravel::str::uuid7(), organization_id: org.id, slug: slug, name: name }).await
}

/// A token (its plaintext is never needed: the screenshots show only its prefix, fixed afterwards).
async fn seed_token(table: &str, owner: i64, name: &str, prefix: &str) -> laravel::Result<()> {
    let token = format!("{prefix}_{}", laravel::str::uuid7().simple());
    let hash = crate::models::token_hash(&token);
    if table == "user_tokens" {
        db::query!(
            "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
             VALUES ({owner}, {name}, {hash}, {prefix}, now(), now())"
        )
        .insert()
        .await?;
    } else {
        db::query!(
            "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
             VALUES ({owner}, {name}, {hash}, {prefix}, now(), now())"
        )
        .insert()
        .await?;
    }
    Ok(())
}

/// Every UUID, token prefix and timestamp the pages show. A person's, an organization's, a project's and a build's UUID
/// come from what names it (an email, a slug, a build's number), never its row id, so a seed added for one screenshot
/// doesn't change the UUIDs others show (a Codeberg webhook's URL has its project's). The rest go by the row's id
/// (ids are fixed in a fresh database).
/// `spread_until`: the last build whose time is spread over the afternoon; later ones are seeded for shots of their own.
async fn fix_ids_and_times(spread_until: i64) -> laravel::Result<()> {
    db::query!(
        "UPDATE users SET pid = md5('users:' || email)::uuid;
         UPDATE organizations SET pid = md5('organizations:' || slug)::uuid;
         UPDATE projects p SET pid = md5('projects:' || o.slug || '/' || p.slug \
           || CASE WHEN p.deleted_at IS NULL THEN '' ELSE ':' || p.id END)::uuid \
           FROM organizations o WHERE o.id = p.organization_id;
         UPDATE builds b SET pid = md5('builds:' || p.pid || '#' || b.number)::uuid FROM projects p WHERE p.id = b.project_id;
         UPDATE snapshots SET pid = md5('snapshots:' || id)::uuid;
         UPDATE users SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE organizations SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE projects SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE memberships SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE blobs SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE renders SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE diffs SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE blobs SET uploaded_at = created_at;
         UPDATE builds SET created_at = timestamptz '2026-11-20 09:00:00+00' + (id - 1) * interval '1 hour', \
           finalized_at = timestamptz '2026-11-20 09:00:00+00' + (id - 1) * interval '1 hour' + interval '2 minutes', \
           completed_at = timestamptz '2026-11-20 09:00:00+00' + (id - 1) * interval '1 hour' + interval '3 minutes', \
           updated_at = timestamptz '2026-11-20 09:00:00+00' + (id - 1) * interval '1 hour' + interval '3 minutes';"
    )
    .unprepared()
    .await?;
    // The builds after web's six (the merge queue's, invoices, blog), up to `spread_until`, spread evenly by position
    // over 14:00-14:55, so however many there are they're all before the screenshots' clock (15:00): an hour apart, the
    // failed invoices build read 'in 1 hour'
    db::query!(
        "UPDATE builds b SET created_at = o.at, finalized_at = o.at + interval '2 minutes', \
           completed_at = o.at + interval '3 minutes', updated_at = o.at + interval '3 minutes' \
         FROM (SELECT id, timestamptz '2026-11-20 14:00:00+00' + (row_number() OVER (ORDER BY id)) \
           * (interval '55 minutes' / COUNT(*) OVER ()) AS at FROM builds WHERE id > 6 AND id <= {spread_until}) o \
         WHERE o.id = b.id"
    )
    .update()
    .await?;
    // Builds seeded after it, for shots of their own: a second apart from 14:56, so adding one never moves another
    // shot's times
    db::query!(
        "UPDATE builds b SET created_at = o.at, finalized_at = o.at + interval '1 second', \
           completed_at = o.at + interval '2 seconds', updated_at = o.at + interval '2 seconds' \
         FROM (SELECT id, timestamptz '2026-11-20 14:56:00+00' \
           + (row_number() OVER (ORDER BY id)) * interval '1 second' AS at FROM builds WHERE id > {spread_until}) o \
         WHERE o.id = b.id"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE snapshots s SET created_at = b.created_at, updated_at = b.completed_at FROM builds b WHERE b.id = s.build_id;
         UPDATE snapshot_pages p SET created_at = s.created_at, updated_at = s.updated_at FROM snapshots s \
           WHERE s.id = p.snapshot_id;
         UPDATE reviews r SET created_at = b.completed_at + interval '20 minutes', \
           updated_at = b.completed_at + interval '20 minutes' FROM builds b WHERE b.id = r.build_id;
         UPDATE comment_threads t SET pid = md5('comment_threads:' || t.id)::uuid, \
           created_at = b.completed_at + interval '1 minute', updated_at = b.completed_at + interval '1 minute' \
           FROM builds b WHERE b.id = t.build_id;
         UPDATE comments c SET pid = md5('comments:' || c.id)::uuid, created_at = t.created_at, \
           updated_at = t.created_at FROM comment_threads t WHERE t.id = c.thread_id;
         UPDATE credit_transactions SET created_at = timestamptz '2026-11-15 09:00:00+00' + id * interval '1 minute', \
           updated_at = timestamptz '2026-11-15 09:00:00+00' + id * interval '1 minute';
         UPDATE credit_transactions c SET created_at = b.completed_at, updated_at = b.completed_at \
           FROM builds b WHERE c.kind = 'build' AND c.build_id = b.id;
         UPDATE project_tokens SET token_prefix = 'vci_' || substr(md5('project_tokens:' || id), 1, 6), \
           created_at = timestamptz '2026-10-31 09:00:00+00', updated_at = timestamptz '2026-10-31 09:00:00+00', \
           last_used_at = timestamptz '2026-11-20 13:00:00+00';
         UPDATE user_tokens SET token_prefix = 'vcu_' || substr(md5('user_tokens:' || id), 1, 6), \
           created_at = timestamptz '2026-10-31 09:00:00+00', updated_at = timestamptz '2026-10-31 09:00:00+00', \
           last_used_at = timestamptz '2026-11-20 13:00:00+00';"
    )
    .unprepared()
    .await?;
    Ok(())
}

struct Seeder<'a> {
    store: &'a BlobStore,
    renderer_version: &'a str,
}

/// One snapshot to send in a build.
enum Item {
    Image {
        name: &'static str,
        png: Vec<u8>,
    },
    Text {
        name: &'static str,
        content_type: &'static str,
        text: String,
    },
    Pdf {
        name: &'static str,
        pages: Vec<PdfPage>,
    },
    /// A PDF registered but never uploaded: the build's snapshot fails with "the PDF was never uploaded".
    MissingPdf {
        name: &'static str,
    },
}

fn error(e: impl std::fmt::Display) -> laravel::Error {
    laravel::Error::msg(e.to_string())
}

/// Where a seeded build is: its commit, branch, pull request and ancestor commits.
#[derive(Clone, Copy)]
struct At<'a> {
    commit: &'a str,
    branch: &'a str,
    pr_number: Option<i32>,
    parents: &'a [&'a str],
}

/// A build call's result, its refusal as an error.
fn outcome(r: Result<Build, Result<super::builds::Invalid, laravel::Error>>) -> laravel::Result<Build> {
    match r {
        Ok(b) => Ok(b),
        Err(Ok(invalid)) => Err(error(invalid)),
        Err(Err(e)) => Err(e),
    }
}

impl Seeder<'_> {
    /// The web app: a baseline, an unchanged build, a PR with every kind of change, and a branch `reviewer` approves.
    async fn web_builds(&self, web: &Project, reviewer: i64) -> laravel::Result<()> {
        let base = web_items;
        let (c1, c2) = (content::WEB_C1, content::WEB_C2);
        self.build(web, c1, "main", None, &[], base()).await?;
        self.build(web, c2, "main", None, &[c1], base()).await?;

        // PR #42: every kind of change.
        let changed = vec![
            Item::Image {
                name: "dashboard/1440-light",
                png: screen(720, 450, Screen { button: [22, 163, 74], ..Screen::default() }),
            },
            // The phone page grew taller: a resized pair.
            Item::Image {
                name: "dashboard/390-light",
                png: screen(195, 520, Screen { footer: true, ..Screen::default() }),
            },
            Item::Image {
                name: "settings/1440-light",
                png: screen(720, 450, Screen { cards: 2, ..Screen::default() }),
            },
            Item::Image {
                name: "checkout/1440-light",
                png: screen(720, 450, Screen { cards: 4, ..Screen::default() }),
            },
            Item::Image {
                name: "pricing/1440-light",
                png: screen(720, 450, Screen { cards: 2, mark: 37, ..Screen::default() }),
            },
            Item::Pdf { name: "receipt.pdf", pages: printed("Printed 11:02 AM", true) },
            Item::Text { name: "api/orders.json", content_type: "application/json", text: orders_json(true) },
            Item::Text { name: "emails/welcome.html", content_type: "text/html", text: welcome_html(true) },
            Item::Text { name: "cli/help.txt", content_type: "text/plain", text: help_text(true) },
        ];
        let c3 = "c3d4e5f60718293a4b5c6d7e8f9012345678901a";
        self.build(web, c3, "checkout-redesign", Some(42), &[c2], changed).await?;

        // A branch whose changes are approved.
        let mut footer = base();
        footer[2] = Item::Image {
            name: "settings/1440-light",
            png: screen(720, 450, Screen { cards: 2, footer: true, ..Screen::default() }),
        };
        let c4 = "d4e5f60718293a4b5c6d7e8f9012345678901a2b";
        let reviewed = self.build(web, c4, "fix-footer", Some(41), &[c2], footer).await?;
        let via = super::reviews::Via::default();
        Box::pin(super::reviews::review(reviewed, Some(reviewer), &via, "approve", None, None))
            .await?
            .map_err(error)?;

        Ok(())
    }

    /// Send a build through the pipeline and return it, completed.
    async fn build(
        &self,
        project: &Project,
        commit: &str,
        branch: &str,
        pr_number: Option<i32>,
        parents: &[&str],
        items: Vec<Item>,
    ) -> laravel::Result<Build> {
        let at = At { commit, branch, pr_number, parents };
        let started = Box::pin(self.start(project, &at, items)).await?;
        Box::pin(self.finish(started)).await
    }

    /// Create a build and send its items, without finalizing it.
    async fn start(&self, project: &Project, at: &At<'_>, items: Vec<Item>) -> laravel::Result<Build> {
        Box::pin(self.start_with(project, at, items, None)).await
    }

    /// [`Seeder::start`], with this visualci.yml (`config`).
    async fn start_with(
        &self,
        project: &Project,
        at: &At<'_>,
        items: Vec<Item>,
        config: Option<serde_json::Value>,
    ) -> laravel::Result<Build> {
        let At { commit, branch, pr_number, parents } = *at;
        let params = CreateParams {
            commit: commit.to_string(),
            branch: branch.to_string(),
            source: None,
            pr_number,
            base_branch: None,
            parent_commits: parents.iter().map(ToString::to_string).collect(),
            mode: "ci".to_string(),
            name: "default".to_string(),
            shard_total: 1,
            subset: false,
            nonce: None,
            config,
            environment: Some("ci".to_string()),
            environment_info: None,
        };
        let build = outcome(super::builds::create(project, &params, None).await)?;
        let settings = BuildSettings::new(project, &build).map_err(error)?;
        for item in items {
            let snapshot = self.snapshot(project, &settings, item).await?;
            snapshot.validate().map_err(error)?;
            super::snapshots::register(&build, &settings, self.renderer_version, &snapshot).await?.map_err(error)?;
        }
        Ok(build)
    }

    /// Finalize a build [`Seeder::start`] made, and return it, completed.
    async fn finish(&self, build: Build) -> laravel::Result<Build> {
        let build = outcome(super::builds::finalize_shard(build, None, false).await)?;
        let id = build.id;
        let concluded = Box::pin(super::processing::exclusive(id, 300, || async {
            let build = Build::find_or_fail(id).await?;
            Box::pin(super::processing::process(build, self.store, self.renderer_version)).await
        }))
        .await?;
        if !concluded {
            return Err(laravel::Error::msg(format!("demo build {id} didn't conclude")));
        }
        Build::find_or_fail(id).await
    }

    /// Store an item's bytes and describe it the way the CLI would.
    async fn snapshot(
        &self,
        project: &Project,
        settings: &BuildSettings<'_>,
        item: Item,
    ) -> laravel::Result<SnapshotParams> {
        let params = |name: &str, kind: &str, fingerprint: String, sha256: String, size: i64, content_type: &str| {
            SnapshotParams {
                name: name.to_string(),
                platform: if kind == "image" { "chrome-linux".to_string() } else { String::new() },
                kind: kind.to_string(),
                fingerprint: Some(fingerprint),
                sha256,
                size,
                content_type: content_type.to_string(),
                threshold: None,
                ignore_anti_aliasing: None,
                engine: None,
                format: None,
                meta: serde_json::json!({}),
                ignore: None,
                error: None,
                unstable: false,
            }
        };
        let size_of = |bytes: &[u8]| i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        Ok(match item {
            Item::Image { name, png } => {
                let fingerprint = visualci_core::image_hash::fingerprint_bytes(&png).map_err(error)?;
                let size = size_of(&png);
                let blob = super::blobs::put(self.store, png, "image/png").await?;
                params(name, "image", fingerprint, blob.sha256, size, "image/png")
            }
            Item::Text { name, content_type, text } => {
                let fingerprint = visualci_core::sha256_hex(text.as_bytes());
                let size = size_of(text.as_bytes());
                let blob = super::blobs::put(self.store, text.into_bytes(), content_type).await?;
                params(name, "text", fingerprint, blob.sha256, size, content_type)
            }
            Item::MissingPdf { name } => {
                let sha = visualci_core::sha256_hex(name.as_bytes());
                params(name, "document", sha.clone(), sha, 2048, "application/pdf")
            }
            Item::Pdf { name, pages } => {
                // The "PDF" is the pages' description; its render is recorded as done with the drawn pages, and their
                // layouts when a `pdf_text_patterns` rule applies.
                let renderer_key = settings.renderer_key(name, None, self.renderer_version);
                let layouts = super::projects::has_text_layout(&renderer_key);
                let mut rendered = Vec::new();
                for page in &pages {
                    let png = page_png(page);
                    let image_fingerprint = visualci_core::image_hash::fingerprint_bytes(&png).map_err(error)?;
                    let text = page.lines.join("\n");
                    let blob = super::blobs::put(self.store, png, "image/png").await?;
                    rendered.push(RenderPage {
                        image: blob.sha256,
                        image_fingerprint,
                        fingerprint: content::page_fingerprint(page, &text),
                        width: page.size[0],
                        height: page.size[1],
                        text_sha: String::new(),
                        layout_sha: String::new(),
                        layout: if layouts { page_layout(page) } else { String::new() },
                        text,
                    });
                }
                let mut source: String = rendered.iter().map(|p| p.fingerprint.as_str()).collect();
                if source.is_empty() {
                    source = name.to_string(); // a PDF with no pages still has bytes
                }
                let fingerprint = visualci_core::sha256_hex(source.as_bytes());
                let blob = super::blobs::put(self.store, source.into_bytes(), "application/pdf").await?;
                let render =
                    super::renders::find_or_queue(project.id, &fingerprint, &renderer_key, &blob.sha256, None).await?;
                let warnings = if pages.is_empty() { vec![super::renders::EMPTY_WARNING.to_string()] } else { vec![] };
                if render.state != "done" {
                    super::renders::complete(render, &rendered, None, &warnings).await?;
                }
                params(name, "document", fingerprint, blob.sha256, blob.size, "application/pdf")
            }
        })
    }
}
