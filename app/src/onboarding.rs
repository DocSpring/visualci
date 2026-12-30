//! Onboarding events: each step a new organization takes from sign-up to its first reviewed build, and each sign
//! that someone is stuck, posted to the team's webhook (`VISUALCI_ONBOARDING_WEBHOOK_URL`, a Fleetlayer channel an
//! agent watches) so the team can help at once.
//!
//! Every minute [`PostOnboardingEvents`] records what happened since (a sweep of the tables, so a step is seen
//! whichever way it was taken: the web app, the API, the CLI or MCP), each under a key that makes it once only, then
//! posts what the webhook hasn't taken yet. The steps: a sign-up, the GitHub App installed, suspended or removed, a
//! project made, a token made, a project's first build, a failed or rejected build or failed snapshots on a project
//! under 30 days old, a project's first review, and the steps someone takes before a project ([`Step`]: Install on
//! GitHub, the demo, the create form, the run-locally docs; [`SetupOutcome`]: where GitHub's setup redirect left
//! them). Someone looks stuck when they signed up 30 minutes ago and have no project (saying which of those steps they
//! took), when an organization's first project is two hours old and none of its projects has a build yet (one post for
//! the organization, naming its projects, however many it linked), or when a build has been processing for 15 minutes
//! or receiving for an hour.
//!
//! Only organizations with a member outside VisualCI's team count: staff accounts and the demo send nothing. The text
//! names organizations and projects, never a person's name or email address: a user is `user:<id>`.

use laravel::db;
use laravel::http::client;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use serde_json::json;

use crate::config::Team;

/// A step someone signed in takes before they have a project, recorded once per person (by [`record`]) so the stuck
/// alert can say what they did besides not installing. Staff and the demo record nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Install on GitHub (`GET /github/install` on its way to GitHub), so the alert can tell "never clicked" from
    /// "clicked, then stopped on GitHub's page".
    InstallClicked,
    /// The demo project or one of its builds, loaded signed in.
    DemoOpened,
    /// The create-a-project-by-hand form, opened (the app posts it).
    CreateFormOpened,
    /// The setup checklist's "run VisualCI locally" link (`GET /cli/local` on its way to the docs).
    DocsOpened,
}

impl Step {
    fn kind(self) -> &'static str {
        match self {
            Self::InstallClicked => "install_clicked",
            Self::DemoOpened => "demo_opened",
            Self::CreateFormOpened => "create_form_opened",
            Self::DocsOpened => "docs_opened",
        }
    }

    fn did(self) -> &'static str {
        match self {
            Self::InstallClicked => "clicked Install on GitHub",
            Self::DemoOpened => "opened the demo build",
            Self::CreateFormOpened => "opened the create-project form",
            Self::DocsOpened => "opened the run-locally docs",
        }
    }
}

/// Record `step` for the user, once per person. Staff and the demo record nothing.
///
/// # Errors
/// On a database error.
pub async fn record(user_id: i64, step: Step) -> laravel::Result<()> {
    let (kind, did) = (step.kind(), step.did());
    db::query!(
        "INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT {kind} || ':' || u.id, {kind}, 'user:' || u.id, 'User ' || u.id || ' ' || {did} \
           || COALESCE(' (organizations: ' || (SELECT string_agg(o.slug, ', ' ORDER BY o.id) FROM memberships m \
                JOIN organizations o ON o.id = m.organization_id WHERE m.user_id = u.id) || ')', '') \
         FROM users u WHERE u.id = {user_id} AND NOT u.staff AND u.email <> 'demo@visualci.com' \
         ON CONFLICT (key) DO NOTHING"
    )
    .statement()
    .await
    .map(|_| ())
}

/// [`record`] from a request on its way somewhere else: a failure is logged, never in the way.
pub async fn note(user_id: i64, step: Step) {
    if let Err(e) = record(user_id, step).await {
        tracing::warn!(error = %e, step = step.kind(), "couldn't record an onboarding step");
    }
}

/// Where `/github/setup` (GitHub's redirect after an install) left someone signed in, named after what they saw.
/// Recorded once per person and outcome ([`setup_reached`]); the stuck alert lists them in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupOutcome {
    /// Set up: sent on to the installation's repository picker.
    SetUp,
    /// Sent through GitHub's sign-in again, so it lists the installation's repositories.
    SignInAgain,
    /// The "Finding your GitHub repositories…" page, while that listing runs.
    Listing,
    /// No `state` from this browser's install: sent to their organization's page, to set it up with a click.
    OrgPage,
    /// No installation ID: "Waiting for GitHub", an organization owner still has to approve the install.
    Approval,
    /// A page saying it went wrong, with its text.
    Error(String),
}

impl SetupOutcome {
    fn kind(&self) -> &'static str {
        match self {
            Self::SetUp => "set_up",
            Self::SignInAgain => "sign_in_again",
            Self::Listing => "listing",
            Self::OrgPage => "org_page",
            Self::Approval => "approval",
            Self::Error(_) => "error",
        }
    }

    fn saw(&self) -> String {
        match self {
            Self::SetUp => "reached the repository picker".into(),
            Self::SignInAgain => "was sent through GitHub's sign-in again to list its repositories".into(),
            Self::Listing => "waited while their GitHub repositories were listed".into(),
            Self::OrgPage => "was sent to their organization's page to set it up with a click".into(),
            Self::Approval => "saw \"Waiting for GitHub\": an organization owner has to approve the install".into(),
            Self::Error(text) => format!("saw an error: {}", text.chars().take(300).collect::<String>()),
        }
    }
}

/// Record where `/github/setup` left the user, once per outcome. Logged on failure, never in the way of the page.
pub async fn setup_reached(user_id: i64, installation_id: Option<&str>, outcome: &SetupOutcome) {
    let (kind, saw) = (outcome.kind(), outcome.saw());
    let installation = installation_id.map_or_else(|| "none".to_string(), str::to_string);
    let recorded = db::query!(
        "INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'setup_' || {kind} || ':' || u.id, 'setup_page', 'user:' || u.id, \
           'User ' || u.id || ' on the GitHub App setup page (installation ' || {installation} || '): ' || {saw} \
         FROM users u WHERE u.id = {user_id} AND NOT u.staff AND u.email <> 'demo@visualci.com' \
         ON CONFLICT (key) DO NOTHING"
    )
    .statement()
    .await;
    if let Err(e) = recorded {
        tracing::warn!(error = %e, outcome = kind, "couldn't record the setup page's outcome");
    }
}

/// How far back a step is looked for. Keys make each one once, so a longer gap after an outage only loses steps
/// older than this.
const WINDOW_HOURS: i32 = 3;
/// An event the webhook hasn't taken after this long fails the heartbeat.
const STALE_MINUTES: i32 = 10;
/// Attempts before an event is given up on (it stays in the table, with its error).
const MAX_ATTEMPTS: i32 = 10;

/// Record the steps taken since the last sweep. Returns how many new events there are.
///
/// # Errors
/// On a database error.
pub async fn collect() -> laravel::Result<u64> {
    let hours = WINDOW_HOURS;
    let mut added = 0;

    // Signed up
    added += db::query!(
        "INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'signed_up:' || u.id, 'signed_up', 'user:' || u.id, \
           'New user ' || u.id || ' signed up' || COALESCE(' with ' || u.signup_via, '') \
           || COALESCE(', in ' || (SELECT string_agg(o.slug, ', ' ORDER BY o.id) FROM memberships m \
                JOIN organizations o ON o.id = m.organization_id WHERE m.user_id = u.id), '') \
         FROM users u \
         WHERE u.created_at > now() - make_interval(hours => {hours}::int) \
           AND NOT u.staff AND u.email <> 'demo@visualci.com' \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // The GitHub App installed, suspended or removed, unless on an organization of VisualCI's own
    added += db::query!(
        "WITH outside AS (SELECT o.id, o.slug FROM organizations o WHERE o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com')), \
         changes AS ( \
           SELECT g.*, 'app_installed' AS kind, g.created_at AS at FROM github_installations g \
           UNION ALL SELECT g.*, 'app_suspended', g.suspended_at FROM github_installations g \
           UNION ALL SELECT g.*, 'app_removed', g.deleted_at FROM github_installations g) \
         INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT c.kind || ':' || c.installation_id || ':' || floor(extract(epoch FROM c.at))::bigint, c.kind, \
           COALESCE(o.slug, 'installation:' || c.installation_id), \
           'GitHub App ' || CASE c.kind WHEN 'app_installed' THEN 'installed on ' WHEN 'app_suspended' \
             THEN 'suspended on ' ELSE 'removed from ' END \
           || CASE WHEN c.account_type = 'Organization' THEN 'GitHub organization ' || c.account_login \
             ELSE 'a personal account' END \
           || ' (installation ' || c.installation_id || ')' || COALESCE(', set up for ' || o.slug, ', not set up yet') \
         FROM changes c LEFT JOIN outside o ON o.id = c.organization_id \
         WHERE c.at > now() - make_interval(hours => {hours}::int) \
           AND (c.organization_id IS NULL OR o.id IS NOT NULL) \
           AND (c.kind <> 'app_installed' OR c.organization_id IS NOT NULL OR c.at < now() - interval '5 minutes') \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // Set up after its install was posted as "not set up yet" (a click on the checklist later): say so
    added += db::query!(
        "INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'app_set_up:' || g.installation_id || ':' || o.id, 'app_set_up', o.slug, \
           'GitHub App installation ' || g.installation_id || ' now set up for ' || o.slug \
         FROM github_installations g JOIN organizations o ON o.id = g.organization_id \
         WHERE g.updated_at > now() - make_interval(hours => {hours}::int) AND o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com') AND EXISTS ( \
           SELECT 1 FROM onboarding_events e WHERE e.key LIKE 'app_installed:' || g.installation_id || ':%' \
             AND e.summary LIKE '%, not set up yet') \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // A project made
    added += db::query!(
        "WITH outside AS (SELECT o.id, o.slug FROM organizations o WHERE o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com')) \
         INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'project_created:' || p.id, 'project_created', o.slug || '/' || p.slug, \
           'Project ' || o.slug || '/' || p.slug || ' created' \
           || CASE WHEN p.repository_public AND p.repository_url IS NOT NULL THEN ' for ' || p.repository_url \
             WHEN p.repository_url IS NOT NULL THEN ' for a private repository' ELSE ', no repository linked' END \
         FROM projects p JOIN outside o ON o.id = p.organization_id \
         WHERE p.created_at > now() - make_interval(hours => {hours}::int) AND p.deleted_at IS NULL \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // A project token made
    added += db::query!(
        "WITH outside AS (SELECT o.id, o.slug FROM organizations o WHERE o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com')) \
         INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'token_created:' || t.id, 'token_created', o.slug || '/' || p.slug, \
           'Token created for ' || o.slug || '/' || p.slug \
           || ' (' || (SELECT count(*) FROM project_tokens t2 WHERE t2.project_id = p.id) || ' in all)' \
         FROM project_tokens t JOIN projects p ON p.id = t.project_id JOIN outside o ON o.id = p.organization_id \
         WHERE t.created_at > now() - make_interval(hours => {hours}::int) AND p.deleted_at IS NULL \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // A project's first build
    added += db::query!(
        "WITH outside AS (SELECT o.id, o.slug FROM organizations o WHERE o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com')) \
         INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'first_build:' || p.id, 'first_build', o.slug || '/' || p.slug, \
           'First build for ' || o.slug || '/' || p.slug || ': #' || b.number || ' on ' || b.branch \
           || COALESCE(' (PR #' || b.pr_number || ')', '') || ', ' || b.mode || ', ' || b.state \
         FROM builds b JOIN projects p ON p.id = b.project_id JOIN outside o ON o.id = p.organization_id \
         WHERE b.created_at > now() - make_interval(hours => {hours}::int) \
           AND b.id = (SELECT min(b2.id) FROM builds b2 WHERE b2.project_id = b.project_id) \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // A build failed, was rejected or has failed snapshots, on a project under 30 days old
    added += db::query!(
        "WITH outside AS (SELECT o.id, o.slug FROM organizations o WHERE o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com')), \
         recent AS ( \
           SELECT b.*, o.slug AS org, p.slug AS project, \
             (SELECT count(*) FROM snapshots s WHERE s.build_id = b.id AND s.state = 'failed') AS failed_snapshots, \
             (SELECT s.error FROM snapshots s WHERE s.build_id = b.id AND s.state = 'failed' \
                ORDER BY s.id LIMIT 1) AS snapshot_error \
           FROM builds b JOIN projects p ON p.id = b.project_id JOIN outside o ON o.id = p.organization_id \
           WHERE b.updated_at > now() - make_interval(hours => {hours}::int) \
             AND p.created_at > now() - interval '30 days' AND p.deleted_at IS NULL \
             AND (b.state = 'failed' OR b.review_state = 'rejected' OR b.state = 'completed')) \
         INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT e.kind || ':' || r.id, e.kind, r.org || '/' || r.project, \
           'Build ' || r.org || '/' || r.project || ' #' || r.number || ' on ' || r.branch || ' ' || e.text \
         FROM recent r CROSS JOIN LATERAL (VALUES \
           ('build_failed', r.state = 'failed', \
             'failed' || COALESCE(' (' || r.error_code || ')', '') || COALESCE(': ' || left(r.error, 300), '')), \
           ('build_rejected', r.review_state = 'rejected', 'was rejected in review'), \
           ('snapshots_failed', r.state = 'completed' AND r.failed_snapshots > 0, \
             'has ' || r.failed_snapshots || CASE WHEN r.failed_snapshots = 1 THEN ' failed snapshot' \
               ELSE ' failed snapshots' END \
             || COALESCE(': ' || left(r.snapshot_error, 300), '')) \
         ) AS e(kind, happened, text) \
         WHERE e.happened \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // A project's first review
    added += db::query!(
        "WITH outside AS (SELECT o.id, o.slug FROM organizations o WHERE o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com')) \
         INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'first_review:' || p.id, 'first_review', o.slug || '/' || p.slug, \
           'First review on ' || o.slug || '/' || p.slug || ': ' || r.action || ' on build #' || b.number \
           || ' from ' || r.source || COALESCE(' (' || r.client_name || ')', '') \
         FROM reviews r JOIN builds b ON b.id = r.build_id JOIN projects p ON p.id = b.project_id \
           JOIN outside o ON o.id = p.organization_id \
         WHERE r.created_at > now() - make_interval(hours => {hours}::int) \
           AND r.id = (SELECT min(r2.id) FROM reviews r2 JOIN builds b2 ON b2.id = r2.build_id \
                       WHERE b2.project_id = p.id) \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // Stuck: signed up over 30 minutes ago (within three days) with no project in any of their organizations. It says
    // which forges they signed in with, and the GitHub App only for someone on GitHub: a GitLab user has none to install
    added += db::query!(
        "INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'stuck_no_project:' || u.id, 'stuck_no_project', 'user:' || u.id, \
           'Stuck? User ' || u.id || ' signed up ' \
           || floor(extract(epoch FROM now() - u.created_at) / 60)::bigint || ' minutes ago and has no project' \
           || COALESCE(' (organizations: ' || (SELECT string_agg(o.slug, ', ' ORDER BY o.id) FROM memberships m \
                JOIN organizations o ON o.id = m.organization_id WHERE m.user_id = u.id) || ')', \
                ' (no organization)') \
           || COALESCE(', signed in with ' || (SELECT string_agg(DISTINCT CASE i.forge WHEN 'github' THEN 'GitHub' \
                WHEN 'gitlab' THEN 'GitLab' ELSE i.forge END, ' and ') FROM identities i WHERE i.user_id = u.id), '') \
           || CASE WHEN NOT EXISTS (SELECT 1 FROM identities i WHERE i.user_id = u.id AND i.forge = 'github') THEN '' \
             WHEN EXISTS (SELECT 1 FROM onboarding_events e WHERE e.key = 'setup_set_up:' || u.id) \
             THEN ', installed the GitHub App and reached the repository picker; chose no repositories' \
             WHEN EXISTS (SELECT 1 FROM onboarding_events e \
                          WHERE e.kind = 'setup_page' AND e.subject = 'user:' || u.id) \
             THEN ', reached the GitHub App setup page: ' || (SELECT string_agg( \
                substr(e.summary, strpos(e.summary, '): ') + 3), ', then ' ORDER BY e.created_at, e.key) \
                FROM onboarding_events e WHERE e.kind = 'setup_page' AND e.subject = 'user:' || u.id) \
             WHEN EXISTS (SELECT 1 FROM user_installations ui WHERE ui.user_id = u.id) \
             THEN ', can reach a GitHub App installation' \
             WHEN EXISTS (SELECT 1 FROM onboarding_events e WHERE e.key = 'install_clicked:' || u.id) \
             THEN ', no GitHub App installation: clicked Install on GitHub, then stopped on GitHub' \
             ELSE ', no GitHub App installation: never clicked Install on GitHub' END \
           || COALESCE('; opened ' || (SELECT string_agg(CASE e.kind WHEN 'demo_opened' THEN 'the demo build' \
                WHEN 'create_form_opened' THEN 'the create-project form' ELSE 'the run-locally docs' END, ', ' \
                ORDER BY e.key) FROM onboarding_events e \
                WHERE e.key IN ('demo_opened:' || u.id, 'create_form_opened:' || u.id, 'docs_opened:' || u.id)), \
                '; never opened the demo build, the create-project form or the run-locally docs') \
         FROM users u \
         WHERE u.created_at < now() - interval '30 minutes' AND u.created_at > now() - interval '3 days' \
           AND NOT u.staff AND u.email <> 'demo@visualci.com' \
           AND NOT EXISTS (SELECT 1 FROM memberships m JOIN projects p ON p.organization_id = m.organization_id \
                           WHERE m.user_id = u.id AND p.deleted_at IS NULL) \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // Stuck: an organization whose first project is two hours old (within three days) and has no build in any
    // project. One post per organization, naming its projects: someone who links three repositories at once is one
    // person stuck, not three.
    added += db::query!(
        "WITH outside AS (SELECT o.id, o.slug FROM organizations o WHERE o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com')), \
         waiting AS ( \
           SELECT o.id, o.slug, count(*) AS projects, min(p.created_at) AS since, \
             array_to_string((array_agg(p.slug ORDER BY p.created_at, p.id))[1:10], ', ') \
             || CASE WHEN count(*) > 10 THEN ' and ' || (count(*) - 10) || ' more' ELSE '' END AS names, \
             count(*) FILTER (WHERE p.forge_installation IS NOT NULL) AS linked, \
             (SELECT count(*) FROM project_tokens t JOIN projects p2 ON p2.id = t.project_id \
              WHERE p2.organization_id = o.id AND p2.deleted_at IS NULL) AS tokens \
           FROM projects p JOIN outside o ON o.id = p.organization_id \
           WHERE p.deleted_at IS NULL \
           GROUP BY o.id, o.slug \
           HAVING NOT EXISTS (SELECT 1 FROM builds b JOIN projects p3 ON p3.id = b.project_id \
                              WHERE p3.organization_id = o.id)) \
         INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'stuck_no_build:org:' || w.id, 'stuck_no_build', w.slug, \
           'Stuck? ' || w.slug || ' has ' \
           || CASE WHEN w.projects = 1 THEN '1 project' ELSE w.projects || ' projects' END \
           || ' and no build yet: ' || w.names || ' (the first made ' \
           || floor(extract(epoch FROM now() - w.since) / 3600)::bigint || ' hours ago), ' \
           || CASE w.tokens WHEN 0 THEN 'no tokens' WHEN 1 THEN '1 token' ELSE w.tokens || ' tokens' END || ', ' \
           || CASE WHEN w.linked = w.projects THEN CASE WHEN w.projects = 1 THEN 'linked' ELSE 'all linked' END \
                || ' to GitHub' \
             WHEN w.linked = 0 THEN 'not linked to a forge' \
             ELSE w.linked || ' of ' || w.projects || ' linked to GitHub' END \
         FROM waiting w \
         WHERE w.since < now() - interval '2 hours' AND w.since > now() - interval '3 days' \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    // Stuck: a build processing for 15 minutes, or receiving for an hour, in the last three days
    added += db::query!(
        "WITH outside AS (SELECT o.id, o.slug FROM organizations o WHERE o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com')) \
         INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'stuck_build:' || b.id || ':' || b.state, 'stuck_build', o.slug || '/' || p.slug, \
           'Stuck? Build ' || o.slug || '/' || p.slug || ' #' || b.number || ' on ' || b.branch || ' has been ' \
           || b.state || ' for ' \
           || floor(extract(epoch FROM now() - COALESCE(b.finalized_at, b.created_at)) / 60)::bigint || ' minutes' \
           || ' (' || jsonb_array_length(b.shards_finalized) || ' of ' || b.shard_total \
           || CASE WHEN b.shard_total = 1 THEN ' shard' ELSE ' shards' END || ' finalized)' \
         FROM builds b JOIN projects p ON p.id = b.project_id JOIN outside o ON o.id = p.organization_id \
         WHERE b.created_at > now() - interval '3 days' AND p.deleted_at IS NULL \
           AND ((b.state = 'processing' AND COALESCE(b.finalized_at, b.created_at) < now() - interval '15 minutes') \
             OR (b.state = 'receiving' AND b.created_at < now() - interval '1 hour')) \
         ON CONFLICT (key) DO NOTHING"
    )
    .update()
    .await?;

    Ok(added)
}

/// Post the events the webhook hasn't taken yet, oldest first. Returns how many it took.
///
/// # Errors
/// On a database error. A refused or failed post is kept for the next run, with its error.
pub async fn deliver(url: &str) -> laravel::Result<usize> {
    let max = MAX_ATTEMPTS;
    let rows = db::query!(
        "SELECT key, kind, subject, summary FROM onboarding_events \
         WHERE sent_at IS NULL AND attempts < {max} ORDER BY created_at, key LIMIT 50"
    )
    .select()
    .await?;
    let mut sent = 0;
    for row in rows {
        let (key, kind, subject, summary): (String, String, String, String) =
            (row.try_get("key")?, row.try_get("kind")?, row.try_get("subject")?, row.try_get("summary")?);
        let body = json!({ "summary": summary, "subject": subject, "event": kind, "key": key });
        let error = match client::post(url).json(&body).timeout(std::time::Duration::from_secs(10)).await {
            Ok(response) if response.successful() => None,
            Ok(response) => Some(format!("the webhook answered {}", response.status())),
            // The URL holds the endpoint's secret: it never reaches the logs or the table
            Err(e) => Some(format!("the webhook couldn't be reached: {}", e.to_string().replace(url, "<webhook>"))),
        };
        match error {
            None => {
                db::query!("UPDATE onboarding_events SET sent_at = now() WHERE key = {key}").update().await?;
                sent += 1;
            }
            Some(error) => {
                tracing::warn!(%key, %error, "onboarding event not posted");
                db::query!(
                    "UPDATE onboarding_events SET attempts = attempts + 1, last_error = {error} WHERE key = {key}"
                )
                .update()
                .await?;
            }
        }
    }
    Ok(sent)
}

/// Record and post onboarding events (every minute); pushes `VISUALCI_ONBOARDING_HEARTBEAT`, failing when the sweep
/// fails or an event has waited over 10 minutes for the webhook. Without a webhook it does nothing.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PostOnboardingEvents;

#[job]
impl PostOnboardingEvents {
    async fn handle(self, team: laravel::config::Section<Team>) -> laravel::Result<()> {
        let Some(url) = team.onboarding_webhook_url.clone() else { return Ok(()) };
        let result = async {
            collect().await?;
            deliver(&url).await?;
            // Keys only need to outlive the sweeps' three-day windows
            db::query!("DELETE FROM onboarding_events WHERE created_at < now() - interval '14 days'").delete().await?;
            let stale = STALE_MINUTES;
            db::query!(
                "SELECT count(*) FROM onboarding_events WHERE sent_at IS NULL \
                 AND created_at < now() - make_interval(mins => {stale}::int)"
            )
            .scalar::<i64>()
            .await
        }
        .await;
        let health = match &result {
            Err(e) => Err(e.to_string()),
            Ok(Some(n)) if *n > 0 => Err(format!("{n} onboarding events waited over {STALE_MINUTES} minutes")),
            Ok(_) => Ok(()),
        };
        crate::heartbeat::push(crate::heartbeat::Heartbeat::Onboarding, health).await;
        result.map(|_| ())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(PostOnboardingEvents).every_minute().without_overlapping().blocking();
}
