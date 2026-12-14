//! cigen's pass-record store (sc-9205): the protocol in cigen's `internal_docs/DIRECTION.md` ("The protocol", and
//! "Keeping untrusted runs from writing trusted passes"), which cigen's client (`src/store/http.rs`) speaks. A job cigen
//! skipped because the same inputs passed before is a pass here; `http::cigen_store` serves it at `/cigen/v1/lookup` and
//! `/cigen/v1/record`.
//!
//! Who's asking comes from the run's GitHub Actions ID token, minted for the audience `cigen` (never VisualCI's own,
//! so a build's token is no good here, nor this one for a build), never from the body:
//!
//! - **The repository** by `repository_id` and its owner by `repository_owner_id`. A renamed repository keeps its
//!   passes; a new one with an old one's name can't read them.
//! - **The scope:** `trusted` for a `push` to the repository's default branch or to a branch its owner lists as trusted
//!   on the account page (`domain::cigen_account`), otherwise the run's ref (`refs/pull/7/merge`). A repository whose
//!   default branch isn't known (`forge::cigen_repositories`) and that lists no branch has no trusted scope: every run
//!   gets its ref's, which never skips on main but is safe.
//! - **The commit and ref** a pass records: the token's, whatever the body says.
//!
//! A lookup reads its own scope, then trusted, so a pull request reads main's passes, main never reads a pull
//! request's, and pull requests can't read each other's. A record writes its own scope only, and only from the events
//! that run their own ref's code ([`RECORDING_EVENTS`]). A lookup with no token (a fork's pull request) names its
//! repository, which must be public, and gets trusted passes only.
//!
//! A pull request merged into the default branch has its passes promoted ([`promote`], queued by
//! `forge::cigen_promotion`). When the merge commit's tree is the tree a pass's commit tested, the pass is copied into
//! trusted for the merge commit. When main moved before the merge, the trees differ and nothing is copied.
//!
//! A pass holds the key, the job's name, the token's commit and ref, the run's link and attempt and cigen's version:
//! nothing the job printed or made. It expires [`EXPIRY_DAYS`] days after it was recorded or last found ([`expire`],
//! from the daily retention job). Each owner has limits ([`Settings`]): over one, a record isn't kept
//! (`{"recorded": false}`) and a lookup is answered 429, and cigen runs the jobs either way. Lookups without a token
//! count per repository and per address instead, never against the owner's. They get the same answer (no passes)
//! for a private repository as for one with no passes here, so they can't tell which repositories use the store.

use laravel::db;
use serde_json::{Value, json};

/// The audience a token must be minted for.
pub const AUDIENCE: &str = "cigen";
/// The most keys one lookup may ask about.
pub const MAX_LOOKUP_KEYS: usize = 256;
/// The only events that may record: those that run their own ref's code. Any other (`pull_request_target`,
/// `workflow_run`, `issue_comment` …) runs a trusted branch's workflow on input it doesn't control.
pub const RECORDING_EVENTS: [&str; 5] = ["push", "pull_request", "merge_group", "workflow_dispatch", "schedule"];
/// A pass expires this many days after it was recorded or last found.
pub const EXPIRY_DAYS: i32 = 30;
/// The longest job name and the longest of a record's other fields kept.
const MAX_JOB: usize = 100;
const MAX_FIELD: usize = 300;

/// The store's limits, for each repository owner.
#[derive(Clone, envschema::Settings)]
#[settings(title = "cigen's pass-record store")]
pub struct Settings {
    /// The most passes one owner (a GitHub user or organization) holds. A record past it isn't kept.
    #[env("VISUALCI_CIGEN_PASSES_PER_OWNER", default = 50_000)]
    pub passes_per_owner: i64,
    /// Records one owner's runs may send in an hour. A record past it isn't kept.
    #[env("VISUALCI_CIGEN_RECORDS_PER_OWNER_HOUR", default = 5_000)]
    pub records_per_owner_hour: u32,
    /// Lookups one owner's runs may send in a minute (a run's planner sends one). Past it a lookup is answered 429,
    /// and cigen runs every job.
    #[env("VISUALCI_CIGEN_LOOKUPS_PER_OWNER_MINUTE", default = 600)]
    pub lookups_per_owner_minute: u32,
    /// Lookups without a token (a fork's pull request) for one repository in a minute, from anyone. They have counts
    /// of their own, so nobody can spend an owner's on its runs.
    #[env("VISUALCI_CIGEN_TOKENLESS_LOOKUPS_PER_REPOSITORY_MINUTE", default = 300)]
    pub tokenless_lookups_per_repository_minute: u32,
    /// Lookups without a token from one address (an IPv4 address, or an IPv6 /48) in a minute.
    #[env("VISUALCI_CIGEN_TOKENLESS_LOOKUPS_PER_ADDRESS_MINUTE", default = 60)]
    pub tokenless_lookups_per_address_minute: u32,
}

/// Whether `key` is a cigen key: `cigen/<scheme>/<generation>/<job id>/<hash>`. Scheme and generation are decimal
/// numbers that fit in 32 bits with no leading zero, the job id is letters, digits, `-` and `_` (at most 100), and the
/// hash is 64 lowercase hex digits (SHA-256, as `cigen hash` prints it).
#[must_use]
pub fn valid_key(key: &str) -> bool {
    let number = |p: &str| {
        (p == "0" || !p.starts_with('0')) && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok()
    };
    let job = |p: &str| valid_job(p);
    let hash = |p: &str| p.len() == 64 && p.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    matches!(key.split('/').collect::<Vec<_>>().as_slice(),
        ["cigen", scheme, generation, j, digest] if number(scheme) && number(generation) && job(j) && hash(digest))
}

fn valid_job(job: &str) -> bool {
    !job.is_empty() && job.len() <= MAX_JOB && job.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Who's asking, from a verified token: the repository, its owner, the scope it reads first and writes, the commit
/// and ref its passes record, and why it may not record, if it may not.
#[derive(Debug, Clone)]
pub struct Caller {
    pub repository_id: i64,
    /// `owner/name`, only to show on the account page.
    pub repository: String,
    pub owner_id: i64,
    pub scope: String,
    pub sha: String,
    pub git_ref: String,
    pub refuse_record: Option<&'static str>,
}

/// The scope a run writes and reads first: `trusted` for a push to the default branch or to a branch one of
/// `patterns` names (the owner's trusted refs: a branch, or one ending in `*` for every branch starting with the rest),
/// otherwise its ref.
#[must_use]
pub fn scope(event: &str, git_ref: &str, default_branch: Option<&str>, patterns: &[String]) -> String {
    let branch = git_ref.strip_prefix("refs/heads/");
    let listed = |b: &str| {
        patterns.iter().any(|p| match p.strip_suffix('*') {
            Some(start) => b.starts_with(start),
            None => b == p,
        })
    };
    let trusted = event == "push" && branch.is_some_and(|b| default_branch == Some(b) || listed(b));
    if trusted { "trusted".into() } else { git_ref.into() }
}

/// The caller a token's claims describe, given the repository's default branch and its owner's trusted refs; `Err`
/// with why it's refused (403).
///
/// # Errors
/// When the token's ref isn't a ref, or its ids aren't numbers.
pub fn caller(
    claims: &crate::forge::github_oidc::Claims,
    default_branch: Option<&str>,
    patterns: &[String],
) -> Result<Caller, &'static str> {
    let (Ok(repository_id), Ok(owner_id)) =
        (claims.repository_id.parse::<i64>(), claims.repository_owner_id.parse::<i64>())
    else {
        return Err("the token's repository ids aren't numbers");
    };
    if !claims.git_ref.starts_with("refs/") || claims.git_ref.len() > MAX_FIELD {
        return Err("the token's `ref` isn't a ref");
    }
    Ok(Caller {
        repository_id,
        repository: claims.repository.chars().take(MAX_FIELD).collect(),
        owner_id,
        scope: scope(&claims.event_name, &claims.git_ref, default_branch, patterns),
        sha: claims.sha.to_ascii_lowercase(),
        git_ref: claims.git_ref.clone(),
        refuse_record: (!RECORDING_EVENTS.contains(&claims.event_name.as_str()))
            .then_some("this event may not record passes: only push, pull_request, merge_group, workflow_dispatch and schedule runs run their own ref's code"),
    })
}

/// The keys a lookup asks about, checked: at most [`MAX_LOOKUP_KEYS`], each a cigen key. Repeats are asked once.
///
/// # Errors
/// What's wrong with the body (a 400).
pub fn lookup_keys(body: &Value) -> Result<Vec<String>, String> {
    let Some(keys) = body["keys"].as_array() else { return Err("`keys` must be a list".into()) };
    if keys.len() > MAX_LOOKUP_KEYS {
        return Err(format!("at most {MAX_LOOKUP_KEYS} keys per lookup"));
    }
    let mut out: Vec<String> = Vec::with_capacity(keys.len());
    for key in keys {
        let Some(key) = key.as_str().filter(|k| valid_key(k)) else {
            return Err(format!("{key} isn't a cigen key"));
        };
        if !out.iter().any(|k| k == key) {
            out.push(key.to_string());
        }
    }
    Ok(out)
}

/// The passes for `keys` in `repository_id`, looking in `scopes` in order: each key at most once, from the first scope
/// that has it, in the order asked. Each pass found counts as a hit, which keeps it from expiring.
///
/// # Errors
/// On a database error.
pub async fn lookup(repository_id: i64, scopes: &[&str], keys: &[String]) -> laravel::Result<Value> {
    let days = EXPIRY_DAYS;
    if keys.is_empty() {
        return Ok(json!({ "passed": [] }));
    }
    let scopes: Vec<String> = scopes.iter().map(ToString::to_string).collect();
    let rows = db::query!(
        "SELECT id, key, scope, sha, ref, run_url, cigen_version, \
           to_char(recorded_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS recorded_at \
         FROM cigen_passes WHERE repository_id = {repository_id} AND scope IN ({...scopes}) AND key IN ({...keys}) \
           AND last_hit_at > now() - make_interval(days => {days})"
    )
    .select()
    .await?;
    let mut passed = Vec::new();
    let mut hit: Vec<i64> = Vec::new();
    for key in keys {
        // The first scope asked that has it
        let found = scopes.iter().find_map(|s| {
            rows.iter().find(|r| {
                r.try_get::<String>("key").is_ok_and(|k| k == *key)
                    && r.try_get::<String>("scope").is_ok_and(|x| x == *s)
            })
        });
        let Some(row) = found else { continue };
        hit.push(row.try_get("id")?);
        let scope: String = row.try_get("scope")?;
        passed.push(json!({
            "key": key,
            "scope": if scope == "trusted" { "trusted" } else { "ref" },
            "sha": row.try_get::<String>("sha")?,
            "ref": row.try_get::<String>("ref")?,
            "run_url": row.try_get::<Option<String>>("run_url")?,
            "recorded_at": row.try_get::<String>("recorded_at")?,
            "cigen_version": row.try_get::<Option<String>>("cigen_version")?,
        }));
    }
    if !hit.is_empty() {
        db::query!("UPDATE cigen_passes SET last_hit_at = now() WHERE id IN ({...hit})").update().await?;
    }
    Ok(json!({ "passed": passed }))
}

/// The owner of a repository with live passes here; `None` when it has none.
///
/// # Errors
/// On a database error.
pub async fn owner_of(repository_id: i64) -> laravel::Result<Option<i64>> {
    let days = EXPIRY_DAYS;
    db::query!(
        "SELECT owner_id FROM cigen_passes WHERE repository_id = {repository_id} \
           AND last_hit_at > now() - make_interval(days => {days}) LIMIT 1"
    )
    .scalar::<i64>()
    .await
}

/// What a record asks to keep, checked.
#[derive(Debug, Clone)]
pub struct Record {
    pub key: String,
    pub job: String,
    pub run_url: Option<String>,
    pub run_attempt: Option<i32>,
    pub cigen_version: Option<String>,
}

/// A record's body, checked: a cigen key, the job's name, and the optional fields capped. `sha` and `ref` in the body
/// are ignored: the token's are recorded.
///
/// # Errors
/// What's wrong with the body (a 400).
pub fn record_body(body: &Value) -> Result<Record, String> {
    let (Some(key), Some(job)) = (body["key"].as_str(), body["job"].as_str()) else {
        return Err("`key` and `job` are required".into());
    };
    if !valid_key(key) {
        return Err(format!("`{key}` isn't a cigen key"));
    }
    if !valid_job(job) {
        return Err(format!("`job` is a job id: letters, digits, `-` and `_`, at most {MAX_JOB}"));
    }
    let text = |field: &str| -> Result<Option<String>, String> {
        match &body[field] {
            Value::Null => Ok(None),
            Value::String(s) if s.len() <= MAX_FIELD && !s.chars().any(char::is_control) => Ok(Some(s.clone())),
            _ => Err(format!("`{field}` is text of at most {MAX_FIELD} characters")),
        }
    };
    let run_url = text("run_url")?.filter(|u| u.starts_with("https://"));
    let run_attempt = match &body["run_attempt"] {
        Value::Null => None,
        v => Some(
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                .and_then(|n| i32::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or("`run_attempt` is a positive number")?,
        ),
    };
    Ok(Record { key: key.into(), job: job.into(), run_url, run_attempt, cigen_version: text("cigen_version")? })
}

/// How a record went: kept now, already there (never changed), or not kept (the owner is over a limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    New,
    Already,
    NotKept,
}

/// Keep `record` in the caller's own scope, unless that scope has the key already (a record is never changed) or the
/// owner holds [`Settings::passes_per_owner`] live passes.
///
/// # Errors
/// On a database error.
pub async fn record(settings: &Settings, caller: &Caller, record: &Record) -> laravel::Result<Recorded> {
    let days = EXPIRY_DAYS;
    let (repository_id, owner_id, scope, key) = (caller.repository_id, caller.owner_id, &caller.scope, &record.key);
    let exists = db::query!(
        "SELECT 1 FROM cigen_passes WHERE repository_id = {repository_id} AND scope = {scope} AND key = {key} \
           AND last_hit_at > now() - make_interval(days => {days})"
    )
    .scalar::<i32>()
    .await?;
    if exists.is_some() {
        return Ok(Recorded::Already);
    }
    let cap = settings.passes_per_owner;
    let held = db::query!(
        "SELECT count(*) FROM (SELECT 1 FROM cigen_passes WHERE owner_id = {owner_id} \
           AND last_hit_at > now() - make_interval(days => {days}) LIMIT {cap}) held"
    )
    .scalar::<i64>()
    .await?
    .unwrap_or(0);
    if held >= settings.passes_per_owner {
        return Ok(Recorded::NotKept);
    }
    let (job, sha, git_ref, repository) = (&record.job, &caller.sha, &caller.git_ref, &caller.repository);
    let (run_url, run_attempt, cigen_version) = (&record.run_url, record.run_attempt, &record.cigen_version);
    // An expired pass with the same key is replaced; a live one (another of the run's jobs got there first) stays. A
    // pass kept is logged in its history (`domain::cigen_account`), which outlives it.
    let inserted: Option<i64> = db::query!(
        "WITH kept AS (INSERT INTO cigen_passes (repository_id, owner_id, scope, key, job, sha, ref, run_url, run_attempt, \
           cigen_version, repository) \
         VALUES ({repository_id}, {owner_id}, {scope}, {key}, {job}, {sha}, {git_ref}, {run_url}, {run_attempt}, \
           {cigen_version}, {repository}) \
         ON CONFLICT (repository_id, scope, key) DO UPDATE SET owner_id = EXCLUDED.owner_id, job = EXCLUDED.job, \
           sha = EXCLUDED.sha, ref = EXCLUDED.ref, run_url = EXCLUDED.run_url, run_attempt = EXCLUDED.run_attempt, \
           cigen_version = EXCLUDED.cigen_version, repository = EXCLUDED.repository, recorded_at = now(), \
           last_hit_at = now() \
         WHERE cigen_passes.last_hit_at <= now() - make_interval(days => {days}) \
         RETURNING owner_id, repository_id, scope, key, job, sha, ref) \
         INSERT INTO cigen_pass_events (owner_id, repository_id, kind, scope, key, job, sha, ref) \
         SELECT owner_id, repository_id, 'recorded', scope, key, job, sha, ref FROM kept RETURNING id"
    )
    .scalar()
    .await?;
    Ok(if inserted.is_some() { Recorded::New } else { Recorded::Already })
}

/// The scope pull request `number`'s runs write: its test merge ref.
#[must_use]
pub fn pull_request_scope(number: i64) -> String {
    format!("refs/pull/{number}/merge")
}

/// Whether `scope` of `repository_id` holds any live pass.
///
/// # Errors
/// On a database error.
pub async fn has_passes(repository_id: i64, scope: &str) -> laravel::Result<bool> {
    let days = EXPIRY_DAYS;
    let found = db::query!(
        "SELECT 1 FROM cigen_passes WHERE repository_id = {repository_id} AND scope = {scope} \
           AND last_hit_at > now() - make_interval(days => {days}) LIMIT 1"
    )
    .scalar::<i32>()
    .await?;
    Ok(found.is_some())
}

/// The commits the live passes in `scope` were recorded for, newest first, at most `limit` of them.
///
/// # Errors
/// On a database error.
pub async fn tested_shas(repository_id: i64, scope: &str, limit: i64) -> laravel::Result<Vec<String>> {
    let days = EXPIRY_DAYS;
    let rows = db::query!(
        "SELECT sha FROM cigen_passes WHERE repository_id = {repository_id} AND scope = {scope} \
           AND last_hit_at > now() - make_interval(days => {days}) \
         GROUP BY sha ORDER BY max(recorded_at) DESC, sha LIMIT {limit}"
    )
    .select()
    .await?;
    rows.iter().map(|r| r.try_get("sha")).collect()
}

/// Copy the live passes in `scope` recorded for one of `shas` into trusted, as passes of commit `sha` on `git_ref`
/// (promotion on merge, `forge::cigen_promotion`). A copy holds the pass's key, job, run link, attempt, cigen's
/// version and repository name, and is logged in the history as recorded. A key trusted holds already stays as it is (a record is never changed), and the owner's
/// [`Settings::passes_per_owner`] caps how many are copied. Returns how many were.
///
/// # Errors
/// On a database error.
pub async fn promote(
    settings: &Settings,
    repository_id: i64,
    scope: &str,
    shas: &[String],
    sha: &str,
    git_ref: &str,
) -> laravel::Result<u64> {
    let days = EXPIRY_DAYS;
    if shas.is_empty() {
        return Ok(0);
    }
    let owner = db::query!(
        "SELECT owner_id FROM cigen_passes WHERE repository_id = {repository_id} AND scope = {scope} \
         ORDER BY id DESC LIMIT 1"
    )
    .scalar::<i64>()
    .await?;
    let Some(owner_id) = owner else { return Ok(0) };
    let cap = settings.passes_per_owner;
    let held = db::query!(
        "SELECT count(*) FROM (SELECT 1 FROM cigen_passes WHERE owner_id = {owner_id} \
           AND last_hit_at > now() - make_interval(days => {days}) LIMIT {cap}) held"
    )
    .scalar::<i64>()
    .await?
    .unwrap_or(0);
    let room = cap - held;
    if room <= 0 {
        return Ok(0);
    }
    // The keys trusted holds live are left out before the limit, so they don't use up the owner's room. Each copy is
    // logged in the history as recorded, so one event stands for each pass copied
    db::query!(
        "WITH kept AS (INSERT INTO cigen_passes (repository_id, owner_id, scope, key, job, sha, ref, run_url, run_attempt, \
           cigen_version, repository) \
         SELECT p.repository_id, p.owner_id, 'trusted', p.key, p.job, {sha}, {git_ref}, p.run_url, p.run_attempt, \
           p.cigen_version, p.repository \
         FROM cigen_passes p WHERE p.repository_id = {repository_id} AND p.scope = {scope} AND p.sha IN ({...shas}) \
           AND p.last_hit_at > now() - make_interval(days => {days}) \
           AND NOT EXISTS (SELECT 1 FROM cigen_passes t WHERE t.repository_id = p.repository_id \
             AND t.scope = 'trusted' AND t.key = p.key AND t.last_hit_at > now() - make_interval(days => {days})) \
         ORDER BY p.id LIMIT {room} \
         ON CONFLICT (repository_id, scope, key) DO UPDATE SET owner_id = EXCLUDED.owner_id, job = EXCLUDED.job, \
           sha = EXCLUDED.sha, ref = EXCLUDED.ref, run_url = EXCLUDED.run_url, run_attempt = EXCLUDED.run_attempt, \
           cigen_version = EXCLUDED.cigen_version, repository = EXCLUDED.repository, recorded_at = now(), \
           last_hit_at = now() \
         WHERE cigen_passes.last_hit_at <= now() - make_interval(days => {days}) \
         RETURNING owner_id, repository_id, scope, key, job, sha, ref) \
         INSERT INTO cigen_pass_events (owner_id, repository_id, kind, scope, key, job, sha, ref) \
         SELECT owner_id, repository_id, 'recorded', scope, key, job, sha, ref FROM kept"
    )
    .update()
    .await
}

/// Delete passes not recorded or found for [`EXPIRY_DAYS`] days, a batch at a time, each logged in its history; then
/// the history older than [`EXPIRY_DAYS`] days. How many passes went.
///
/// # Errors
/// On a database error.
pub async fn expire() -> laravel::Result<u64> {
    let days = EXPIRY_DAYS;
    let mut total = 0;
    loop {
        let n = db::query!(
            "WITH gone AS (DELETE FROM cigen_passes WHERE id IN (SELECT id FROM cigen_passes \
               WHERE last_hit_at <= now() - make_interval(days => {days}) LIMIT 5000) \
               RETURNING owner_id, repository_id, scope, key, job, sha, ref) \
             INSERT INTO cigen_pass_events (owner_id, repository_id, kind, scope, key, job, sha, ref) \
             SELECT owner_id, repository_id, 'expired', scope, key, job, sha, ref FROM gone"
        )
        .update()
        .await?;
        total += n;
        if n < 5000 {
            break;
        }
    }
    loop {
        let n = db::query!(
            "DELETE FROM cigen_pass_events WHERE id IN (SELECT id FROM cigen_pass_events \
               WHERE at <= now() - make_interval(days => {days}) LIMIT 5000)"
        )
        .delete()
        .await?;
        if n < 5000 {
            break;
        }
    }
    Ok(total)
}

#[cfg(test)]
#[path = "cigen_store_tests.rs"]
mod tests;
