//! Review reminders (sc-12356): a build whose changes have waited for a review for [`WAIT_MINUTES`] is named to the
//! people who can approve in its project, by email ([`Kind::ReviewWaiting`]) and in the project's Slack channel
//! (`domain::slack`). Agents review most builds within minutes, so the wait is what keeps this quiet.
//!
//! A build is due one when it finished with changes waiting for review (`build.waiting`'s condition: completed, its
//! review pending), at least [`WAIT_MINUTES`] ago and at most [`LOOK_BACK_DAYS`] ago (so older builds never get one
//! when this ships), is a CI build (a local run waits only for its own person), isn't a rerun that follows another
//! build, wasn't replaced by a newer build of its suite on its branch (`waiting::replaced`) and has no newer one still
//! receiving or processing, on a live project with `review_reminders` on.
//!
//! One reminder per pull request (or branch, without one) per UTC day, naming its newest due build: the dedupe key
//! `review_waiting:<project>:pr-<n>|branch-<name>:<yyyy-mm-dd>` is recorded in `review_reminders`, and the emails and
//! the Slack delivery are queued in the same transaction under it, so a push that replaces the build doesn't send it
//! again that day, and a reminder is recorded exactly when its messages are. Emails go to the members with Write or
//! Admin whom the project's approver rules let approve (`approvers::allowed`; someone who approves only through a
//! GitHub team isn't emailed, since telling takes a call to GitHub), each unless they turned these emails off
//! (`users.email_review_waiting`, through the outbox).
//!
//! Run by [`super::DeliverEmails`] before each delivery (every five minutes at least), so a failure here fails the
//! emails heartbeat. Slack posts are retried by the project webhook deliveries and don't hold up the emails.

use std::collections::HashSet;

use laravel::db;

use super::{Kind, To, queue_in};
use crate::domain::{approvers, builds, slack, waiting};
use crate::models::{Build, Organization, Project};

/// How long a build's changes wait for a review before anyone is reminded.
pub const WAIT_MINUTES: i32 = 15;
/// How far back a build may have finished and still get a reminder.
pub const LOOK_BACK_DAYS: i32 = 3;
/// How long the record of a reminder is kept.
const KEEP_DAYS: i32 = 30;

/// Remind people of every build due a reminder. Returns how many reminders were sent (one per pull request or branch).
///
/// # Errors
/// On a database error.
pub async fn queue_due() -> laravel::Result<usize> {
    let keep = KEEP_DAYS;
    db::query!("DELETE FROM review_reminders WHERE created_at < now() - make_interval(days => {keep}::int)")
        .update()
        .await?;
    let (wait, days) = (WAIT_MINUTES, LOOK_BACK_DAYS);
    let ids: Vec<i64> = db::query!(
        "SELECT b.id FROM builds b JOIN projects p ON p.id = b.project_id \
         WHERE b.review_state = 'pending' AND b.state = 'completed' AND b.mode = 'ci' \
           AND b.covered_by_build_id IS NULL \
           AND b.completed_at <= now() - make_interval(mins => {wait}::int) \
           AND b.completed_at > now() - make_interval(days => {days}::int) \
           AND p.review_reminders AND p.deleted_at IS NULL \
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
    let day: String = db::query!("SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD')")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("no date from the database"))?;
    let due = Build::query().filter(Build::id.is_in(ids)).order_by(Build::id.desc()).get().await?;
    let gone = waiting::replaced(&due).await?;
    let mut seen = HashSet::new();
    let mut sent = 0;
    // Newest first: the first of each pull request or branch is the one its reminder names
    for build in due.iter().filter(|b| !gone.contains(&b.id)) {
        let about = match build.pr_number {
            Some(pr) => format!("pr-{pr}"),
            None => format!("branch-{}", build.branch),
        };
        if !seen.insert((build.project_id, about.clone())) {
            continue;
        }
        let key = format!("review_waiting:{}:{about}:{day}", build.project_id);
        sent += usize::from(remind(build, &key).await?);
    }
    Ok(sent)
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

/// Queue the reminder for one build under `key`, unless it was sent already. Returns whether it's new.
async fn remind(build: &Build, key: &str) -> laravel::Result<bool> {
    let seen: Option<i64> = db::query!("SELECT id FROM review_reminders WHERE dedupe_key = {key}").scalar().await?;
    if seen.is_some() {
        return Ok(false);
    }
    let project = Project::find_or_fail(build.project_id).await?;
    let org = Organization::find_or_fail(project.organization_id).await?;
    let people = reviewers(&project).await?;
    let id = build.id;
    let since: String = db::query!(
        "SELECT to_char(completed_at AT TIME ZONE 'UTC', 'FMDD FMMonth YYYY \"at\" HH24:MI \"UTC\"') \
         FROM builds WHERE id = {id}"
    )
    .scalar()
    .await?
    .unwrap_or_default();
    let changes = i64::try_from(builds::stats(build).changes()).unwrap_or(i64::MAX);
    let kind = Kind::ReviewWaiting {
        project: project.slug.clone(),
        build_number: build.number,
        branch: build.branch.clone(),
        pr_number: build.pr_number,
        changes,
        since,
    };
    let path = format!("{}/{}", org.slug, project.slug);
    let app_url = laravel::config().section::<crate::config::HostUrls>().app_url().trim_end_matches('/').to_string();
    let url = format!("{app_url}/{path}/builds/{}", build.number);
    let slack_body = project
        .slack_webhook_enc
        .is_some()
        .then(|| slack::message(&path, build.number, &build.branch, build.pr_number, changes, &url));
    let (project_id, org_id) = (project.id, org.id);
    let recorded = db::transaction(async |tx| {
        let inserted: Option<i64> = db::query!(
            tx,
            "INSERT INTO review_reminders (project_id, build_id, dedupe_key) VALUES ({project_id}, {id}, {key}) \
             ON CONFLICT (dedupe_key) DO NOTHING RETURNING id"
        )
        .scalar()
        .await?;
        let Some(reminder) = inserted else { return Ok(None) };
        let mut emails = 0;
        for person in &people {
            emails += queue_in(tx, &kind, To::User(*person), Some(org_id), key).await?;
        }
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
        let count = i32::try_from(emails).unwrap_or(i32::MAX);
        db::query!(tx, "UPDATE review_reminders SET emails = {count}, slack = {posted} WHERE id = {reminder}")
            .update()
            .await?;
        Ok(Some(posted))
    })
    .await?;
    let Some(posted) = recorded else { return Ok(false) };
    // The emails go out with this delivery run; the Slack post with the webhook deliveries, now and every minute
    if posted && let Err(e) = crate::jobs::project_webhooks::DeliverWebhooks.dispatch().await {
        // Recorded: the one-minute run posts it.
        tracing::warn!(build = id, error = %e, "couldn't queue the Slack reminder's delivery");
    }
    tracing::info!(build = id, project = project_id, key, "review reminder queued");
    Ok(true)
}
