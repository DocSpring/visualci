//! Review reminders (sc-12356): a build whose changes have waited for a review for [`WAIT_MINUTES`] is named to the
//! people who can approve in its project, by email ([`Kind::ReviewWaiting`], one a day per person) and in the project's Slack channel
//! (`domain::slack`). Agents review most builds within minutes, so the wait is what keeps this quiet.
//!
//! A build is due one when it finished with changes waiting for review (`build.waiting`'s condition: completed, its
//! review pending), at least [`WAIT_MINUTES`] ago and at most [`LOOK_BACK_DAYS`] ago and not before reminders started
//! (`VISUALCI_REVIEW_REMINDERS_SINCE`, else when they arrived on this database and never before [`SINCE`], so builds
//! already waiting then never get one), is a CI build (a local run waits only for its own person), isn't a rerun that
//! follows another build, wasn't replaced by a newer build of its suite on its branch (`waiting::replaced`) and has no newer one still
//! receiving or processing, on a live project with `review_reminders` on. A merge queue's build never gets one (its
//! branch is `gh-readonly-queue/…`, or a snapshot of it was settled by composition): its pull requests were reviewed,
//! and what it still waits for shows on them (`forge::queue_notice`).
//!
//! Slack gets one post per pull request (or branch, without one) in any [`GAP_HOURS`], naming its newest due build.
//! Each post is a row in `review_reminders`, recorded in one transaction with its Slack delivery (queued under
//! `review_waiting:<its id>`), after checking again, with the build's row locked, that the build still waits: a review
//! that lands between the look and the reminder means none. The transaction holds a lock on the pull request, so two
//! runs at once record one.
//!
//! Email goes to each person at most once in [`GAP_HOURS`] for each organization ([`email_due`]): one email naming the
//! newest due build of every pull request or branch there that waits for them, newest first. One email per pull
//! request sent netizencrane's only member five in ten hours (20 Dec 2026). It goes to the members with Write or Admin
//! whom the project's approver rules let approve (`approvers::allowed`; someone who approves only through a GitHub team
//! isn't emailed, since telling takes a call to GitHub), each unless they turned these emails off
//! (`users.email_review_waiting`, through the outbox).
//!
//! Run by [`super::DeliverEmails`] before each delivery (every five minutes at least), so a failure here fails the
//! emails heartbeat. Slack posts are retried by the project webhook deliveries and don't hold up the emails.

use std::collections::HashSet;

use laravel::db;

use super::{Kind, To, WaitingBuild, queue_in};
use crate::domain::{approvers, builds, merge_queue, slack, waiting};
use crate::models::{Build, Organization, Project};

/// How long a build's changes wait for a review before anyone is reminded.
pub const WAIT_MINUTES: i32 = 15;
/// How far back a build may have finished and still get a reminder.
pub const LOOK_BACK_DAYS: i32 = 3;
/// When reminders launched: a build that finished before then never gets one, nor one that finished before they arrived
/// on this database (`review_reminders_started`, an upgrade's migration). Without it the first run after the launch
/// would have reminded every team of each build that had waited, up to [`LOOK_BACK_DAYS`] old, at once.
/// `VISUALCI_REVIEW_REMINDERS_SINCE` replaces both.
pub const SINCE: &str = "2026-12-11T03:10:00Z";
/// The least time between two reminders for one pull request (or branch).
pub const GAP_HOURS: i32 = 24;
/// How long the record of a reminder is kept.
const KEEP_DAYS: i32 = 30;

/// The setting for these reminders: when they start.
#[derive(Clone, envschema::Settings)]
#[settings(title = "Review reminders")]
pub struct ReviewReminders {
    /// Builds that finished before this time (RFC 3339) never get a reminder. Unset, it's when reminders arrived on
    /// this server's database (an upgrade's migration), and never before their launch, 2026-12-11T03:10:00Z, so the
    /// builds already waiting then aren't all reminded at once.
    #[env("VISUALCI_REVIEW_REMINDERS_SINCE", example = "2026-12-11T03:10:00Z")]
    pub since: Option<Rfc3339>,
}

/// A point in time written in RFC 3339 (`2026-12-11T03:10:00Z`), with its offset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rfc3339(pub laravel::time::Timestamp);

impl envschema::Value for Rfc3339 {
    const KIND: &'static str = "RFC 3339 time";

    fn parse(raw: &str) -> Result<Self, String> {
        raw.trim()
            .parse()
            .map(Self)
            .map_err(|e| format!("expected an RFC 3339 time with its offset, such as 2026-12-11T03:10:00Z ({e})"))
    }

    fn show(&self) -> String {
        self.0.to_string()
    }
}

/// Remind people of every build due a reminder. Returns how many reminders were sent (one per pull request or branch).
///
/// # Errors
/// On a database error.
pub async fn queue_due() -> laravel::Result<usize> {
    let keep = KEEP_DAYS;
    db::query!("DELETE FROM review_reminders WHERE created_at < now() - make_interval(days => {keep}::int)")
        .update()
        .await?;
    let (wait, days, launch) = (WAIT_MINUTES, LOOK_BACK_DAYS, SINCE);
    let since = laravel::config().section::<ReviewReminders>().since.map(|t| t.0);
    let ids: Vec<i64> = db::query!(
        "SELECT b.id FROM builds b JOIN projects p ON p.id = b.project_id \
         WHERE b.review_state = 'pending' AND b.state = 'completed' AND b.mode = 'ci' \
           AND b.covered_by_build_id IS NULL \
           AND b.completed_at <= now() - make_interval(mins => {wait}::int) \
           AND b.completed_at > now() - make_interval(days => {days}::int) \
           AND b.completed_at >= COALESCE({since}::timestamptz, GREATEST({launch}::timestamptz, \
             (SELECT max(started_at) FROM review_reminders_started))) \
           AND p.review_reminders AND p.deleted_at IS NULL AND b.branch NOT LIKE 'gh-readonly-queue/%' \
           AND NOT EXISTS (SELECT 1 FROM snapshots s WHERE s.build_id = b.id \
             AND COALESCE(jsonb_exists(s.meta, 'composed_prs'), false)) \
           AND NOT EXISTS (SELECT 1 FROM builds n WHERE n.project_id = b.project_id AND n.branch = b.branch \
             AND n.name = b.name AND n.environment = b.environment AND n.mode = b.mode AND n.id > b.id \
             AND n.state IN ('receiving', 'processing') AND n.covered_by_build_id IS NULL) \
         ORDER BY b.id DESC LIMIT 1000"
    )
    .select_as::<i64>()
    .await?;
    if ids.is_empty() {
        return Ok(0);
    }
    let due = Build::query().filter(Build::id.is_in(ids)).order_by(Build::id.desc()).get().await?;
    let gone = waiting::replaced(&due).await?;
    let mut seen = HashSet::new();
    // Newest first: the first of each pull request or branch is the one its reminder names
    let newest: Vec<&Build> = due
        .iter()
        .filter(|b| !gone.contains(&b.id) && merge_queue::queued_pr(&b.branch).is_none() && seen.insert(about(b)))
        .collect();
    let mut sent = 0;
    for build in &newest {
        sent += usize::from(remind(build).await?);
    }
    email_due(&newest).await?;
    Ok(sent)
}

/// Email each person who can approve in these builds' projects, at most once in [`GAP_HOURS`] for each organization:
/// one email naming every build of the organization that waits for them, newest first. Five emails in ten hours, one
/// per pull request and one for main, reached netizencrane's only member, whose agents opened a pull request an hour
/// (20 Dec 2026). Returns how many emails were queued.
///
/// # Errors
/// On a database error.
pub async fn email_due(newest: &[&Build]) -> laravel::Result<usize> {
    let mut projects = std::collections::HashMap::new();
    // (organization, person) to their builds, newest first
    let mut owed: std::collections::BTreeMap<(i64, i64), Vec<(&Build, String)>> = std::collections::BTreeMap::new();
    for build in newest {
        if let std::collections::hash_map::Entry::Vacant(e) = projects.entry(build.project_id) {
            let project = Project::find_or_fail(build.project_id).await?;
            let people = reviewers(&project).await?;
            e.insert((project, people));
        }
        let (project, people) = &projects[&build.project_id];
        for person in people {
            owed.entry((project.organization_id, *person)).or_default().push((build, project.slug.clone()));
        }
    }
    // Most runs after a person's email find it sent lately: one query leaves them out before anything is read for them
    let people: Vec<i64> = owed.keys().map(|(_, person)| *person).collect();
    if people.is_empty() {
        return Ok(0);
    }
    let gap = GAP_HOURS;
    let lately = db::query!(
        "SELECT DISTINCT organization_id, user_id FROM emails WHERE kind = 'review_waiting' \
           AND user_id IN ({...people}) AND created_at > now() - make_interval(hours => {gap}::int)"
    )
    .select()
    .await?;
    for row in &lately {
        if let (Ok(Some(org)), Ok(Some(person))) =
            (row.try_get::<Option<i64>>("organization_id"), row.try_get::<Option<i64>>("user_id"))
        {
            owed.remove(&(org, person));
        }
    }
    // When each build named finished, read once for all of them
    let mut ids: Vec<i64> = owed.values().flatten().map(|(b, _)| b.id).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(0);
    }
    let since: std::collections::HashMap<i64, String> = db::query!(
        "SELECT id, to_char(completed_at AT TIME ZONE 'UTC', 'FMDD FMMonth YYYY \"at\" HH24:MI \"UTC\"') AS since \
         FROM builds WHERE id IN ({...ids})"
    )
    .select()
    .await?
    .iter()
    .filter_map(|r| Some((r.try_get::<i64>("id").ok()?, r.try_get::<Option<String>>("since").ok()??)))
    .collect();
    let mut queued = 0;
    for ((org_id, person), builds) in owed {
        let items: Vec<(i64, WaitingBuild)> = builds
            .iter()
            .map(|(build, project)| {
                (
                    build.id,
                    WaitingBuild {
                        project: project.clone(),
                        build_number: build.number,
                        branch: build.branch.clone(),
                        pr_number: build.pr_number,
                        changes: i64::try_from(builds::stats(build).changes()).unwrap_or(i64::MAX),
                        since: since.get(&build.id).cloned().unwrap_or_default(),
                    },
                )
            })
            .collect();
        queued += email(org_id, person, &items).await?;
    }
    Ok(queued)
}

/// One person's email for one organization, unless they had one for it in the last [`GAP_HOURS`] (checked again under
/// a lock, so two runs at once record one): the builds that still wait when it's recorded (a review or a newer push
/// since the look takes a build off).
async fn email(org_id: i64, person: i64, items: &[(i64, WaitingBuild)]) -> laravel::Result<usize> {
    let ids: Vec<i64> = items.iter().map(|(id, _)| *id).collect();
    let gap = GAP_HOURS;
    db::transaction(async |tx| {
        let lock = format!("review_waiting_email:{org_id}:{person}");
        db::query!(tx, "SELECT 1 FROM pg_advisory_xact_lock(hashtext({lock}))").scalar::<i32>().await?;
        let lately: Option<i64> = db::query!(
            tx,
            "SELECT id FROM emails WHERE kind = 'review_waiting' AND user_id = {person} \
               AND organization_id = {org_id} AND created_at > now() - make_interval(hours => {gap}::int) LIMIT 1"
        )
        .scalar()
        .await?;
        if lately.is_some() {
            return Ok(0);
        }
        let still: Vec<i64> = db::query!(
            tx,
            "SELECT b.id FROM builds b WHERE b.id IN ({...ids}) AND b.state = 'completed' \
               AND b.review_state = 'pending' AND b.covered_by_build_id IS NULL \
               AND NOT EXISTS (SELECT 1 FROM builds n WHERE n.project_id = b.project_id AND n.branch = b.branch \
                 AND n.name = b.name AND n.environment = b.environment AND n.mode = b.mode AND n.id > b.id \
                 AND n.covered_by_build_id IS NULL \
                 AND (n.state IN ('receiving', 'processing') OR (n.state = 'completed' \
                   AND n.review_state IN ('pending', 'approved', 'auto_approved', 'rejected')))) \
             FOR UPDATE OF b"
        )
        .select_as::<i64>()
        .await?;
        let mut waiting = items.iter().filter(|(id, _)| still.contains(id)).map(|(_, w)| w.clone());
        let Some(newest) = waiting.next() else { return Ok(0) };
        let kind = Kind::ReviewWaiting {
            project: newest.project,
            build_number: newest.build_number,
            branch: newest.branch,
            pr_number: newest.pr_number,
            changes: newest.changes,
            since: newest.since,
            more: waiting.collect(),
        };
        let key = format!("review_waiting:{org_id}:{person}:{}", laravel::str::uuid7().simple());
        queue_in(tx, &kind, To::User(person), Some(org_id), &key).await
    })
    .await
}

/// The members who can approve in the project (Write or Admin, and its approver rules let them), by user ID.
///
/// # Errors
/// On a database error.
pub async fn reviewers(project: &Project) -> laravel::Result<Vec<i64>> {
    let org = project.organization_id;
    let members: Vec<i64> = db::query!(
        "SELECT user_id FROM memberships WHERE organization_id = {org} AND role IN ('member', 'admin') ORDER BY user_id"
    )
    .select_as::<i64>()
    .await?;
    let rules = approvers::rules(project).await?;
    Ok(members.into_iter().filter(|id| approvers::allowed(&rules, *id) == Some(true)).collect())
}

/// What a reminder is about: the build's project and pull request (`12:pr-34`), or its branch without one
/// (`12:branch-main`).
#[must_use]
pub fn about(build: &Build) -> String {
    match build.pr_number {
        Some(pr) => format!("{}:pr-{pr}", build.project_id),
        None => format!("{}:branch-{}", build.project_id, build.branch),
    }
}

/// Whether the pull request (or branch) had a reminder in the last [`GAP_HOURS`].
async fn reminded_lately(about: &str) -> laravel::Result<bool> {
    let gap = GAP_HOURS;
    let lately: Option<i64> = db::query!(
        "SELECT id FROM review_reminders WHERE about = {about} \
           AND created_at > now() - make_interval(hours => {gap}::int) LIMIT 1"
    )
    .scalar()
    .await?;
    Ok(lately.is_some())
}

/// Queue the reminder for one build, unless its pull request (or branch) had one in the last [`GAP_HOURS`], it's a
/// merge queue's, or it no longer waits for review when the reminder would be recorded. Returns whether it was sent.
///
/// # Errors
/// On a database error.
pub async fn remind(build: &Build) -> laravel::Result<bool> {
    let about = about(build);
    if merge_queue::queued_pr(&build.branch).is_some() || reminded_lately(&about).await? {
        return Ok(false);
    }
    let project = Project::find_or_fail(build.project_id).await?;
    let org = Organization::find_or_fail(project.organization_id).await?;
    let id = build.id;
    let changes = i64::try_from(builds::stats(build).changes()).unwrap_or(i64::MAX);
    let path = format!("{}/{}", org.slug, project.slug);
    let app_url = laravel::config().section::<crate::config::HostUrls>().app_url().trim_end_matches('/').to_string();
    let url = format!("{app_url}/{path}/builds/{}", build.number);
    let slack_body = project
        .slack_webhook_enc
        .is_some()
        .then(|| slack::message(&path, build.number, &build.branch, build.pr_number, changes, &url));
    let project_id = project.id;
    let gap = GAP_HOURS;
    let recorded = db::transaction(async |tx| {
        // One run at a time per pull request, so two can't both find no reminder and each record one
        db::query!(tx, "SELECT 1 FROM pg_advisory_xact_lock(hashtext('review_waiting:' || {about}))")
            .scalar::<i32>()
            .await?;
        // Still waiting, with its row locked so a review waits for this to commit: approved, rejected, closed or
        // replaced since the look, it gets none
        let waits: Option<i64> = db::query!(
            tx,
            "SELECT b.id FROM builds b WHERE b.id = {id} AND b.state = 'completed' AND b.review_state = 'pending' \
               AND b.covered_by_build_id IS NULL \
               AND NOT EXISTS (SELECT 1 FROM builds n WHERE n.project_id = b.project_id AND n.branch = b.branch \
                 AND n.name = b.name AND n.environment = b.environment AND n.mode = b.mode AND n.id > b.id \
                 AND n.covered_by_build_id IS NULL \
                 AND (n.state IN ('receiving', 'processing') OR (n.state = 'completed' \
                   AND n.review_state IN ('pending', 'approved', 'auto_approved', 'rejected')))) \
             FOR UPDATE OF b"
        )
        .scalar()
        .await?;
        let lately: Option<i64> = db::query!(
            tx,
            "SELECT id FROM review_reminders WHERE about = {about} \
               AND created_at > now() - make_interval(hours => {gap}::int) LIMIT 1"
        )
        .scalar()
        .await?;
        if waits.is_none() || lately.is_some() {
            return Ok(None);
        }
        let reminder: i64 = db::query!(
            tx,
            "INSERT INTO review_reminders (project_id, build_id, about) VALUES ({project_id}, {id}, {about}) \
             RETURNING id"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("no id for the reminder"))?;
        // Its own key: after 24 hours the next reminder's post isn't taken for this one's
        let key = format!("review_waiting:{reminder}");
        let key = key.as_str();
        let mut posted = false;
        if let Some(body) = &slack_body {
            let event = slack::EVENT;
            let queued: Option<i64> = db::query!(
                tx,
                "INSERT INTO webhook_deliveries (project_id, build_id, event, dedupe_key, payload) \
                 VALUES ({project_id}, {id}, {event}, {key}, {body}) ON CONFLICT (dedupe_key) DO NOTHING RETURNING id"
            )
            .scalar()
            .await?;
            posted = queued.is_some();
        }
        db::query!(tx, "UPDATE review_reminders SET slack = {posted} WHERE id = {reminder}").update().await?;
        Ok(Some(posted))
    })
    .await?;
    let Some(posted) = recorded else { return Ok(false) };
    // The emails go out with this delivery run; the Slack post with the webhook deliveries, now and every minute
    if posted && let Err(e) = crate::jobs::project_webhooks::DeliverWebhooks.dispatch().await {
        // Recorded: the one-minute run posts it.
        tracing::warn!(build = id, error = %e, "couldn't queue the Slack reminder's delivery");
    }
    tracing::info!(build = id, project = project_id, about, "review reminder queued");
    Ok(true)
}
