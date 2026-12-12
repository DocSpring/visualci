//! Which projects the hourly sync checks now ([`super::refresh`]): each once a day, in an hour of its own.

use laravel::db;

/// Projects checked once a day: the hour (UTC) a project is due in, from its id, so the checks spread over the day.
const HOURS: i64 = 24;

/// The projects due for their daily check now (GitHub's and gitlab.com's, as `project` takes them: linked to a repository, or still marked open source or public, in this
/// hour's share and not checked in the last hour, or not checked for over a day): linked projects whose default
/// branch was never followed first (`default_branch::follow`), then the longest unchecked, and last those whose check
/// keeps erroring, tried again hourly for a day and daily after that. The hourly
/// sync checks them with [`super::refresh`] (`sync::recheck_due`).
///
/// # Errors
/// On a database error.
pub async fn due_now() -> laravel::Result<Vec<i64>> {
    let hour = laravel::now().timestamp().as_second().div_euclid(3600).rem_euclid(HOURS);
    let (day, share) = (HOURS + 1, HOURS);
    db::query!(
        "SELECT id FROM projects WHERE (forge = 'github' OR forge IS NULL OR (forge = 'gitlab' AND (repository_url IS NULL \
             OR (forge_installation = 'bot' AND lower(repository_url) LIKE 'https://gitlab.com/%')))) AND deleted_at IS NULL \
           AND (repository_url IS NOT NULL OR open_source OR repository_public) \
           AND (repository_checked_at IS NULL \
             OR repository_checked_at < now() - make_interval(hours => {day}::int) \
             OR (id % {share} = {hour} AND repository_checked_at < now() - interval '1 hour')) \
           AND (repository_check_failed_since IS NULL OR repository_check_attempted_at < now() - \
             CASE WHEN repository_check_failed_since > now() - interval '1 day' THEN interval '1 hour' \
               ELSE interval '1 day' END) \
         ORDER BY repository_check_failed_since IS NOT NULL, \
           repository_url IS NOT NULL AND repository_default_branch IS NULL DESC, repository_checked_at NULLS FIRST, id"
    )
    .select()
    .await?
    .iter()
    .map(|r| r.try_get("id"))
    .collect::<Result<_, _>>()
}
