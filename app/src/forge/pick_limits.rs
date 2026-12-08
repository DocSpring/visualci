//! How many repositories people may make into projects (sc-9144): each repository a pick makes into a project takes
//! about ten GitHub calls, some as the App itself, whose rate limit every customer shares. Past either limit, a pick is
//! refused with the time to try again.

use laravel::db;

use super::installations::refused;

/// The most repositories one person picks in an hour, and one organization in a day.
pub const PICKS_PER_PERSON_PER_HOUR: i64 = 500;
pub const PICKS_PER_ORGANIZATION_PER_DAY: i64 = 2000;

/// Picks (repositories, and the time each pick leaves the window) within a window, oldest first.
async fn picks_in_window(user_id: Option<i64>, organization_id: Option<i64>) -> laravel::Result<Vec<(i64, String)>> {
    let rows = match (user_id, organization_id) {
        (Some(user_id), _) => {
            db::query!(
                "SELECT jsonb_array_length(requested)::BIGINT AS n, \
                   to_char((created_at + interval '1 hour') AT TIME ZONE 'UTC', 'HH24:MI') || ' UTC' || \
                     CASE WHEN ((created_at + interval '1 hour') AT TIME ZONE 'UTC')::date \
                       <> (now() AT TIME ZONE 'UTC')::date \
                     THEN to_char((created_at + interval '1 hour') AT TIME ZONE 'UTC', ' \"on\" FMDD Mon') ELSE '' END \
                     AS free_at \
                 FROM repository_imports WHERE user_id = {user_id} AND created_at > now() - interval '1 hour' \
                 ORDER BY created_at"
            )
            .select()
            .await?
        }
        (None, Some(organization_id)) => {
            db::query!(
                "SELECT jsonb_array_length(requested)::BIGINT AS n, \
                   to_char((created_at + interval '1 day') AT TIME ZONE 'UTC', 'HH24:MI') || ' UTC' || \
                     CASE WHEN ((created_at + interval '1 day') AT TIME ZONE 'UTC')::date \
                       <> (now() AT TIME ZONE 'UTC')::date \
                     THEN to_char((created_at + interval '1 day') AT TIME ZONE 'UTC', ' \"on\" FMDD Mon') ELSE '' END \
                     AS free_at \
                 FROM repository_imports WHERE organization_id = {organization_id} \
                   AND created_at > now() - interval '1 day' ORDER BY created_at"
            )
            .select()
            .await?
        }
        (None, None) => Vec::new(),
    };
    rows.iter().map(|r| Ok((r.try_get::<i64>("n")?, r.try_get::<String>("free_at")?))).collect()
}

/// When a pick of `wanted` fits under `limit`, given the picks in the window: `None` now, else the time enough of them
/// have left it (`14:20 UTC`, with the day when it isn't today: `09:05 UTC on 5 Dec`).
#[must_use]
pub fn fits_at(picks: &[(i64, String)], wanted: i64, limit: i64) -> Option<String> {
    let used: i64 = picks.iter().map(|(n, _)| n).sum();
    let mut over = used + wanted - limit;
    if over <= 0 {
        return None;
    }
    for (n, free_at) in picks {
        over -= n;
        if over <= 0 {
            return Some(free_at.clone());
        }
    }
    picks.last().map(|(_, at)| at.clone())
}

/// Refuse a pick of `wanted` repositories past either limit, saying when to try again.
pub(super) async fn within(user_id: i64, organization_id: i64, wanted: usize) -> laravel::Result<()> {
    let wanted = i64::try_from(wanted).unwrap_or(i64::MAX);
    let mine = picks_in_window(Some(user_id), None).await?;
    if let Some(at) = fits_at(&mine, wanted, PICKS_PER_PERSON_PER_HOUR) {
        let used: i64 = mine.iter().map(|(n, _)| n).sum();
        return Err(refused(
            429,
            format!(
                "You've added {used} repositories in the last hour, and the most is {PICKS_PER_PERSON_PER_HOUR} an hour: \
                 try again at {at}."
            ),
        ));
    }
    let theirs = picks_in_window(None, Some(organization_id)).await?;
    if let Some(at) = fits_at(&theirs, wanted, PICKS_PER_ORGANIZATION_PER_DAY) {
        let used: i64 = theirs.iter().map(|(n, _)| n).sum();
        return Err(refused(
            429,
            format!(
                "This organization has added {used} repositories in the last day, and the most is \
                 {PICKS_PER_ORGANIZATION_PER_DAY} a day: try again at {at}."
            ),
        ));
    }
    Ok(())
}
