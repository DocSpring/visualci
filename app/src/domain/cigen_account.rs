//! cigen's pass store on the account page (sc-9205): whose passes a person sees, what they hold, why a job ran, and
//! purging them. `domain::cigen_store` has the store itself; `http::cigen_account` serves this at
//! `/api/ui/me/cigen`.
//!
//! Passes belong to a GitHub owner (a person or an organization), by GitHub's id. Who sees an owner's ([`owners`]):
//!
//! - **The person whose GitHub account it is** manages it.
//! - **A GitHub organization's** passes belong to the VisualCI organization its App installation is set up for: that
//!   organization's admins manage them, and its other members see them.
//!
//! Nobody else does, staff included. An owner with no installation that isn't a person's own account isn't listed:
//! installing the App is how its people reach its passes.
//!
//! Each owner may list trusted refs for each of its repositories: branches whose pushes record trusted passes, as the
//! default branch's do (release branches). It's also how a private repository without the App, whose default branch
//! VisualCI can't read, gets a trusted scope. What happened to passes (recorded, expired, purged and by whom) is
//! logged in `cigen_pass_events` apart from the passes, for [`why`], and deleted after [`EXPIRY_DAYS`] days.

use laravel::db;
use serde_json::{Value, json};

use super::cigen_store::{EXPIRY_DAYS, valid_key};

/// The most trusted refs one repository lists, and the longest.
pub const MAX_TRUSTED_REFS: usize = 20;
const MAX_PATTERN: usize = 200;
/// The most passes, repositories and history events one answer lists.
const LISTED: i64 = 50;
const REPOSITORIES: i64 = 100;
const TIME: &str = "YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"";

/// A GitHub owner whose passes a person sees, and whether they may change them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub id: i64,
    pub login: String,
    /// `User` or `Organization`, as GitHub says.
    pub kind: String,
    pub manage: bool,
}

/// The owners `user_id` sees, their own account first, then by login.
///
/// # Errors
/// On a database error.
pub async fn owners(user_id: i64) -> laravel::Result<Vec<Owner>> {
    let rows = db::query!(
        "SELECT forge_user_id AS id, login, 'User' AS kind, true AS manage FROM identities \
           WHERE user_id = {user_id} AND forge = 'github' AND site = '' \
         UNION ALL \
         SELECT g.account_id, g.account_login, g.account_type, m.role = 'admin' FROM github_installations g \
           JOIN memberships m ON m.organization_id = g.organization_id AND m.user_id = {user_id} \
           WHERE g.deleted_at IS NULL"
    )
    .select()
    .await?;
    let mut out: Vec<Owner> = Vec::new();
    for row in &rows {
        let Ok(id) = row.try_get::<String>("id")?.parse::<i64>() else { continue };
        let manage: bool = row.try_get("manage")?;
        match out.iter_mut().find(|o| o.id == id) {
            Some(o) => o.manage |= manage,
            None => out.push(Owner { id, login: row.try_get("login")?, kind: row.try_get("kind")?, manage }),
        }
    }
    // The person's own account first (identities come first), then organizations by login
    if out.len() > 1 {
        out[1..].sort_by_key(|o| o.login.to_lowercase());
    }
    Ok(out)
}

/// The owner `owner_id`, if `user_id` sees it.
///
/// # Errors
/// On a database error.
pub async fn owner(user_id: i64, owner_id: i64) -> laravel::Result<Option<Owner>> {
    Ok(owners(user_id).await?.into_iter().find(|o| o.id == owner_id))
}

/// Whether any of the owners has a live pass: the account menu links to the page only then.
///
/// # Errors
/// On a database error.
pub async fn any_passes(owners: &[Owner]) -> laravel::Result<bool> {
    let (ids, days) = (owner_ids(owners), EXPIRY_DAYS);
    if ids.is_empty() {
        return Ok(false);
    }
    let found = db::query!(
        "SELECT 1 FROM cigen_passes WHERE owner_id IN ({...ids}) \
           AND last_hit_at > now() - make_interval(days => {days}) LIMIT 1"
    )
    .scalar::<i32>()
    .await?;
    Ok(found.is_some())
}

fn owner_ids(owners: &[Owner]) -> Vec<i64> {
    owners.iter().map(|o| o.id).collect()
}

/// One owner's usage and repositories: live passes held against `cap`, passes recorded in the last 24 hours, and for
/// each repository (newest record first) its name, passes, trusted passes, newest record and trusted refs.
///
/// # Errors
/// On a database error.
pub async fn summary(owner: &Owner, cap: i64) -> laravel::Result<Value> {
    let (owner_id, days) = (owner.id, EXPIRY_DAYS);
    let rows = db::query!(
        "SELECT repository_id, \
           (array_agg(repository ORDER BY recorded_at DESC) FILTER (WHERE repository IS NOT NULL))[1] AS name, \
           count(*) AS passes, count(*) FILTER (WHERE scope = 'trusted') AS trusted, \
           to_char(max(recorded_at) AT TIME ZONE 'UTC', {TIME}) AS newest \
         FROM cigen_passes WHERE owner_id = {owner_id} AND last_hit_at > now() - make_interval(days => {days}) \
         GROUP BY repository_id ORDER BY max(recorded_at) DESC LIMIT {REPOSITORIES}"
    )
    .select()
    .await?;
    let held = db::query!(
        "SELECT count(*) FROM cigen_passes WHERE owner_id = {owner_id} \
           AND last_hit_at > now() - make_interval(days => {days})"
    )
    .scalar::<i64>()
    .await?
    .unwrap_or(0);
    let recorded = db::query!(
        "SELECT count(*) FROM cigen_pass_events WHERE owner_id = {owner_id} AND kind = 'recorded' \
           AND at > now() - interval '1 day'"
    )
    .scalar::<i64>()
    .await?
    .unwrap_or(0);
    let refs = db::query!(
        "SELECT repository_id, pattern FROM cigen_trusted_refs WHERE owner_id = {owner_id} ORDER BY pattern"
    )
    .select()
    .await?;
    let mut repositories = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: i64 = row.try_get("repository_id")?;
        let patterns: Vec<String> = refs
            .iter()
            .filter(|r| r.try_get::<i64>("repository_id").is_ok_and(|r| r == id))
            .map(|r| r.try_get("pattern"))
            .collect::<Result<_, _>>()?;
        repositories.push(json!({
            "id": id,
            "name": row.try_get::<Option<String>>("name")?,
            "passes": row.try_get::<i64>("passes")?,
            "trusted": row.try_get::<i64>("trusted")?,
            "newest": row.try_get::<String>("newest")?,
            "trusted_refs": patterns,
        }));
    }
    Ok(json!({
        "id": owner.id.to_string(),
        "login": owner.login,
        "kind": owner.kind,
        "manage": owner.manage,
        "passes": held,
        "cap": cap,
        "recorded_today": recorded,
        "repositories": repositories,
    }))
}

/// Whether `repository_id` has a live pass of `owner_id`'s: a repository is an owner's to see only then.
///
/// # Errors
/// On a database error.
pub async fn holds(owner_id: i64, repository_id: i64) -> laravel::Result<bool> {
    let days = EXPIRY_DAYS;
    let found = db::query!(
        "SELECT 1 FROM cigen_passes WHERE owner_id = {owner_id} AND repository_id = {repository_id} \
           AND last_hit_at > now() - make_interval(days => {days}) LIMIT 1"
    )
    .scalar::<i32>()
    .await?;
    Ok(found.is_some())
}

/// A repository's newest live passes, [`LISTED`] at most, one job's (every matrix entry: the key's job id) when `job`
/// is given.
///
/// # Errors
/// On a database error.
pub async fn passes(owner_id: i64, repository_id: i64, job: Option<&str>) -> laravel::Result<Value> {
    let days = EXPIRY_DAYS;
    let rows = db::query!(
        "SELECT key, job, scope, sha, ref, run_url, \
           to_char(recorded_at AT TIME ZONE 'UTC', {TIME}) AS recorded_at, \
           to_char(last_hit_at AT TIME ZONE 'UTC', {TIME}) AS last_hit_at \
         FROM cigen_passes WHERE owner_id = {owner_id} AND repository_id = {repository_id} \
           AND last_hit_at > now() - make_interval(days => {days}) \
           AND ({job}::text IS NULL OR split_part(key, '/', 4) = {job}) \
         ORDER BY recorded_at DESC, id DESC LIMIT {LISTED}"
    )
    .select()
    .await?;
    let list: Vec<Value> = rows.iter().map(pass).collect::<laravel::Result<_>>()?;
    Ok(json!({ "passes": list }))
}

fn pass(row: &db::AnyRow) -> laravel::Result<Value> {
    let scope: String = row.try_get("scope")?;
    Ok(json!({
        "key": row.try_get::<String>("key")?,
        "job": row.try_get::<String>("job")?,
        "trusted": scope == "trusted",
        "sha": row.try_get::<String>("sha")?,
        "ref": row.try_get::<String>("ref")?,
        "run_url": row.try_get::<Option<String>>("run_url")?,
        "recorded_at": row.try_get::<String>("recorded_at")?,
        "last_hit_at": row.try_get::<String>("last_hit_at")?,
    }))
}

/// Why a job ran: what the store holds for `key` in a repository. `passes` are its live passes (a run reads its own
/// ref's scope, then trusted). Without any, `events` is what happened to it (recorded, expired, purged and who by,
/// newest first), and `newest_of_job` is the job's newest live trusted pass with another key: the job's inputs
/// changed since that commit.
///
/// # Errors
/// On a database error.
pub async fn why(owner_id: i64, repository_id: i64, key: &str) -> laravel::Result<Value> {
    let days = EXPIRY_DAYS;
    let job = key.split('/').nth(3).unwrap_or_default();
    let live = db::query!(
        "SELECT key, job, scope, sha, ref, run_url, \
           to_char(recorded_at AT TIME ZONE 'UTC', {TIME}) AS recorded_at, \
           to_char(last_hit_at AT TIME ZONE 'UTC', {TIME}) AS last_hit_at \
         FROM cigen_passes WHERE owner_id = {owner_id} AND repository_id = {repository_id} AND key = {key} \
           AND last_hit_at > now() - make_interval(days => {days}) ORDER BY scope = 'trusted' DESC, recorded_at DESC"
    )
    .select()
    .await?;
    let events = db::query!(
        "SELECT e.kind, e.scope, e.sha, e.ref, u.name AS by_name, to_char(e.at AT TIME ZONE 'UTC', {TIME}) AS at \
         FROM cigen_pass_events e LEFT JOIN users u ON u.id = e.by_user \
         WHERE e.owner_id = {owner_id} AND e.repository_id = {repository_id} AND e.key = {key} \
         ORDER BY e.at DESC, e.id DESC LIMIT 10"
    )
    .select()
    .await?;
    let newest = db::query!(
        "SELECT key, job, scope, sha, ref, run_url, \
           to_char(recorded_at AT TIME ZONE 'UTC', {TIME}) AS recorded_at, \
           to_char(last_hit_at AT TIME ZONE 'UTC', {TIME}) AS last_hit_at \
         FROM cigen_passes WHERE owner_id = {owner_id} AND repository_id = {repository_id} AND scope = 'trusted' \
           AND split_part(key, '/', 4) = {job} AND key <> {key} \
           AND last_hit_at > now() - make_interval(days => {days}) ORDER BY recorded_at DESC LIMIT 1"
    )
    .select()
    .await?;
    let events: Vec<Value> = events
        .iter()
        .map(|e| {
            Ok(json!({
                "kind": e.try_get::<String>("kind")?,
                "trusted": e.try_get::<String>("scope")? == "trusted",
                "sha": e.try_get::<String>("sha")?,
                "ref": e.try_get::<String>("ref")?,
                "by": e.try_get::<Option<String>>("by_name")?,
                "at": e.try_get::<String>("at")?,
            }))
        })
        .collect::<laravel::Result<_>>()?;
    Ok(json!({
        "key": key,
        "passes": live.iter().map(pass).collect::<laravel::Result<Vec<_>>>()?,
        "events": events,
        "newest_of_job": newest.first().map(pass).transpose()?,
    }))
}

/// Which passes a purge deletes: all of an owner's, or one repository's, narrowed to one job (every matrix entry: the
/// key's job id) or to keys starting with a prefix.
#[derive(Debug, Clone, Default)]
pub struct Purge {
    pub repository_id: Option<i64>,
    pub job: Option<String>,
    pub prefix: Option<String>,
}

impl Purge {
    /// Checked: a job id as cigen writes it, or a prefix of a key (`cigen/1/0/test/` or longer). A job or prefix
    /// narrows one repository's passes only.
    ///
    /// # Errors
    /// What's wrong (a 422).
    pub fn checked(self) -> Result<Self, String> {
        if (self.job.is_some() || self.prefix.is_some()) && self.repository_id.is_none() {
            return Err("a job or key prefix purges one repository's passes: name the repository".into());
        }
        if self.job.is_some() && self.prefix.is_some() {
            return Err("purge by a job or by a key prefix, not both".into());
        }
        if let Some(job) = &self.job
            && !valid_key(&format!("cigen/0/0/{job}/{}", "0".repeat(64)))
        {
            return Err("a job is the job's id in its keys: letters, digits, `-` and `_`".into());
        }
        if let Some(prefix) = &self.prefix
            && !(prefix.starts_with("cigen/") && prefix.len() <= 200 && prefix.bytes().all(|b| b.is_ascii_graphic()))
        {
            return Err("a key prefix starts with `cigen/`".into());
        }
        Ok(self)
    }
}

/// Delete the owner's live and expired passes that `purge` names, each logged as purged by `by`; how many went.
///
/// # Errors
/// On a database error.
pub async fn purge(owner_id: i64, by: i64, purge: &Purge) -> laravel::Result<u64> {
    let (repository_id, job, prefix) = (purge.repository_id, &purge.job, &purge.prefix);
    let mut total = 0;
    loop {
        let n = db::query!(
            "WITH gone AS (DELETE FROM cigen_passes WHERE id IN (SELECT id FROM cigen_passes \
               WHERE owner_id = {owner_id} \
                 AND ({repository_id}::bigint IS NULL OR repository_id = {repository_id}) \
                 AND ({job}::text IS NULL OR split_part(key, '/', 4) = {job}) \
                 AND ({prefix}::text IS NULL OR starts_with(key, {prefix})) LIMIT 5000) \
               RETURNING owner_id, repository_id, scope, key, job, sha, ref) \
             INSERT INTO cigen_pass_events (owner_id, repository_id, kind, scope, key, job, sha, ref, by_user) \
             SELECT owner_id, repository_id, 'purged', scope, key, job, sha, ref, {by} FROM gone"
        )
        .update()
        .await?;
        total += n;
        if n < 5000 {
            break;
        }
    }
    Ok(total)
}

/// Trusted ref patterns, checked: each a branch name (no `refs/heads/`), or one ending in `*` for every branch that
/// starts with the rest, never `*` alone; [`MAX_TRUSTED_REFS`] at most. Repeats go; the rest stay in order.
///
/// # Errors
/// What's wrong (a 422).
pub fn trusted_patterns(patterns: &[String]) -> Result<Vec<String>, String> {
    if patterns.len() > MAX_TRUSTED_REFS {
        return Err(format!("at most {MAX_TRUSTED_REFS} trusted refs for a repository"));
    }
    let mut out: Vec<String> = Vec::new();
    for p in patterns {
        let p = p.trim();
        let start = p.strip_suffix('*').unwrap_or(p);
        let branch_like = !start.is_empty()
            && p.len() <= MAX_PATTERN
            && !start.contains('*')
            && !p.starts_with("refs/")
            && !p.starts_with('/')
            && !p.contains("..")
            && p.bytes().all(|b| b.is_ascii_graphic() && !b"~^:?[\\".contains(&b));
        if !branch_like {
            return Err(format!("`{p}` isn't a branch name, or a branch name ending in `*`"));
        }
        if !out.iter().any(|o| o == p) {
            out.push(p.to_string());
        }
    }
    Ok(out)
}

/// Replace a repository's trusted refs with `patterns` (checked by [`trusted_patterns`]).
///
/// # Errors
/// On a database error.
pub async fn set_trusted(owner_id: i64, repository_id: i64, patterns: &[String], by: i64) -> laravel::Result<()> {
    let patterns = patterns.to_vec();
    db::transaction(async |_| {
        db::query!("DELETE FROM cigen_trusted_refs WHERE owner_id = {owner_id} AND repository_id = {repository_id}")
            .update()
            .await?;
        for pattern in &patterns {
            db::query!(
                "INSERT INTO cigen_trusted_refs (owner_id, repository_id, pattern, added_by) \
                 VALUES ({owner_id}, {repository_id}, {pattern}, {by})"
            )
            .update()
            .await?;
        }
        Ok(())
    })
    .await
}

/// The trusted refs a repository's owner lists, for the store's scope. Another owner's (the repository moved) don't
/// count.
///
/// # Errors
/// On a database error.
pub async fn trusted(owner_id: i64, repository_id: i64) -> laravel::Result<Vec<String>> {
    let rows = db::query!(
        "SELECT pattern FROM cigen_trusted_refs WHERE owner_id = {owner_id} AND repository_id = {repository_id}"
    )
    .select()
    .await?;
    rows.iter().map(|r| r.try_get("pattern")).collect()
}

#[cfg(test)]
#[path = "cigen_account_tests.rs"]
mod tests;
