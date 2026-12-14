//! Builds: one CI (or local) run of a project. A build receives snapshots, waits for their renders, compares them with
//! its baselines and concludes `unchanged`, `changes` or `failed`.

use laravel::db::{self, Json};
use laravel::model::{create, update};
use serde::Deserialize;

use super::build_settings::BuildSettings;
use crate::models::{Build, Project};

/// Credits, by what each thing costs to run. A snapshot check (the fingerprint lookup for every snapshot a build
/// sends, changed or not) is the unit. A text diff is cheap, an image diff costs more, drawing a PDF page the most.
pub const CREDITS_PER_SNAPSHOT_CHECK: i64 = 1;
/// A group whose hash matched its baseline's, or a whole build whose manifest matched.
pub const CREDITS_PER_GROUP_CHECK: i64 = 1;
pub const CREDITS_PER_TEXT_DIFF: i64 = 5;
pub const CREDITS_PER_IMAGE_DIFF: i64 = 10;
pub const CREDITS_PER_RENDERED_PAGE: i64 = 20;

/// The most ancestor commits a build keeps.
pub const MAX_PARENT_COMMITS: usize = 200;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateParams {
    pub commit: String,
    /// Required, except with `source: "folder"`, where empty or left out means the project's default branch.
    #[serde(default)]
    pub branch: String,
    /// `folder`: screenshots published from a folder outside git (`visualci publish`), with no branch of their own.
    /// Only then does a build without a branch go to the default branch: a CI run that failed to find its branch must
    /// not land there.
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default, deserialize_with = "super::lenient::optional")]
    pub pr_number: Option<i32>,
    /// The branch the pull request merges into: the build compares with what it approved. Without one, the default
    /// branch.
    #[serde(default)]
    pub base_branch: Option<String>,
    /// Ancestor commits, nearest first, for finding the baseline.
    #[serde(default)]
    pub parent_commits: Vec<String>,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default = "default_shards", deserialize_with = "super::lenient::number")]
    pub shard_total: i32,
    /// The build only has some of the project's snapshots: missing ones aren't "removed".
    #[serde(default)]
    pub subset: bool,
    /// Parallel shards that each create the build pass the same nonce (the CI workflow's id, say) and all get the
    /// same build back.
    pub nonce: Option<String>,
    /// The repository's `visualci.yml`, as JSON. Its fields override the project's settings for this build.
    #[serde(default)]
    pub config: Option<serde_json::Value>,
    /// Where the build ran: `ci`, `local-mac`, `local-linux`. Screenshots keep a baseline set per environment.
    /// Default: `ci` for CI builds, `local` for local ones.
    #[serde(default)]
    pub environment: Option<String>,
    /// Details for the UI: `{provider, job_url}` in CI, `{user, machine, dirty}` on a laptop.
    #[serde(default)]
    pub environment_info: Option<serde_json::Value>,
    /// The CI job creating it, from the request's header (`http::api::ci_job`), never the body.
    #[serde(skip)]
    pub ci_job: Option<super::ci_jobs::CiJob>,
}

/// What a request that sends only a commit gets: serde's own defaults (`ci`, `default`, one shard), never a second copy.
impl Default for CreateParams {
    fn default() -> Self {
        serde_json::from_value(serde_json::json!({ "commit": "" })).expect("every field but commit has a default")
    }
}

fn default_mode() -> String {
    "ci".to_string()
}
fn default_name() -> String {
    "default".to_string()
}
const fn default_shards() -> i32 {
    1
}

/// The longest reason a build may give for having no snapshots on purpose.
pub const EMPTY_REASON_MAX: usize = 200;

/// Why a build that was sent no snapshots failed.
pub const EMPTY_BUILD: &str = "No snapshots were sent, so nothing was compared. Check the paths the upload was given \
                               (or visualci.yml's uploads), or finalize with --allow-empty when an empty build is on \
                               purpose.";

pub use visualci_report::comment::Stats;

/// A request a client got wrong: the API answers 422 (or 409 for [`Invalid::Conflict`]) with the message.
#[derive(Debug)]
pub enum Invalid {
    Message(String),
    Conflict(String),
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(m) | Self::Conflict(m) => f.write_str(m),
        }
    }
}

/// The outcome of a domain call: `Err(Ok(invalid))` for the client's mistake, `Err(Err(e))` for the server's.
pub type Outcome<T> = Result<T, Result<Invalid, laravel::Error>>;

fn invalid<T>(message: impl Into<String>) -> Outcome<T> {
    Err(Ok(Invalid::Message(message.into())))
}

fn server<T>(e: laravel::Error) -> Outcome<T> {
    Err(Err(e))
}

/// Make a build (or, for a nonce that already made one, return that build).
///
/// Whether a string can be a commit: 1 to 64 letters and digits (a commit SHA).
#[must_use]
pub fn id_like(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The environment a build gets: the one it names, or `ci` or `local` by its mode.
fn environment_of(params: &CreateParams) -> String {
    params
        .environment
        .clone()
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| if params.mode == "ci" { "ci".into() } else { "local".into() })
}

/// Whether a build's parameters are ones [`create`] takes, on their own, before any project is looked at: the
/// message for the first that isn't. A source folder build may leave the branch out (it gets the default branch).
///
/// # Errors
/// The message for the client.
pub fn check(params: &CreateParams) -> Result<(), String> {
    if !["ci", "local"].contains(&params.mode.as_str()) {
        return Err("mode must be ci or local".into());
    }
    if params.source.as_ref().is_some_and(|s| s != "folder") {
        return Err("source must be folder".into());
    }
    if params.commit.is_empty() || (params.branch.is_empty() && params.source.as_deref() != Some("folder")) {
        return Err("commit and branch are required".into());
    }
    if !id_like(&params.commit) {
        return Err("commit must be 1 to 64 letters and digits (a commit SHA)".into());
    }
    if params.parent_commits.iter().any(|c| !id_like(c)) {
        return Err("parent_commits must be commit SHAs".into());
    }
    if params.branch.len() > 255 || params.branch.chars().any(char::is_control) {
        return Err("branch must be at most 255 characters".into());
    }
    if params.base_branch.as_ref().is_some_and(|b| b.len() > 255 || b.chars().any(char::is_control)) {
        return Err("base_branch must be at most 255 characters".into());
    }
    if params.name.trim().is_empty() || params.name.len() > 100 {
        return Err("name must be 1 to 100 characters".into());
    }
    if params.nonce.as_ref().is_some_and(|n| n.is_empty() || n.len() > 200) {
        return Err("nonce must be 1 to 200 characters".into());
    }
    if !(1..=1000).contains(&params.shard_total) {
        return Err("shard_total must be 1 to 1000".into());
    }
    let environment = environment_of(params);
    // A local build's environment is `local` or `local-*`, and a CI build's never is, so a laptop's check runs never
    // land in a set CI builds (or `visualci publish`, a CI-mode build in an environment it names) feed, such as a
    // gallery's.
    let local_env = environment == "local" || environment.starts_with("local-");
    if (params.mode == "local" && !local_env) || (params.mode == "ci" && local_env) {
        return Err(format!(
            "a {} build can't have environment {environment:?}: local builds use local or local-<name>, and CI \
             builds can't",
            params.mode
        ));
    }
    if !super::environments::valid(&environment) {
        return Err("environment must be lowercase letters, digits and dashes (ci, local-mac, local-linux)".into());
    }
    match &params.environment_info {
        Some(v @ serde_json::Value::Object(_)) if v.to_string().len() <= 4096 => {}
        Some(serde_json::Value::Null) | None => {}
        Some(_) => return Err("environment_info must be an object under 4 KB".into()),
    }
    match &params.config {
        Some(v) if !v.is_null() => super::build_settings::validate_config(v).map(|_| ()),
        _ => Ok(()),
    }
}

/// # Errors
/// `Invalid` for bad parameters; else on a database error.
pub async fn create(project: &Project, params: &CreateParams, creator: Option<i64>) -> Outcome<Build> {
    if let Err(message) = check(params) {
        return invalid(message);
    }
    let defaulted;
    let params = if params.branch.is_empty() && params.source.as_deref() == Some("folder") {
        defaulted = CreateParams { branch: project.default_branch.clone(), ..params.clone() };
        &defaulted
    } else {
        params
    };
    // A base branch names nothing on a build without a pull request, on the default branch, or as the build's own
    // branch: a push build mustn't take another branch's approvals (`baselines::base_branch` checks again).
    let base_branch = params.base_branch.clone().filter(|b| {
        !b.is_empty() && *b != params.branch && params.pr_number.is_some() && params.branch != project.default_branch
    });
    let environment = environment_of(params);
    let environment_info = match &params.environment_info {
        Some(v @ serde_json::Value::Object(_)) => v.clone(),
        _ => serde_json::json!({}),
    };
    let config = match &params.config {
        Some(v) if !v.is_null() => match super::build_settings::validate_config(v) {
            Ok(c) => Some(c),
            Err(m) => return invalid(m),
        },
        _ => None,
    };
    let parents: Vec<String> = params.parent_commits.iter().take(MAX_PARENT_COMMITS).cloned().collect();
    let project_id = project.id;
    let made = db::transaction(async |_| {
        // Numbering (and nonce lookups) one at a time per project.
        db::query!("SELECT id FROM projects WHERE id = {project_id} FOR UPDATE").select().await?;
        if let Some(nonce) = &params.nonce {
            let existing = Build::query()
                .filter(Build::project_id.eq(project_id) & Build::nonce.eq(nonce.as_str()))
                .first()
                .await?;
            if let Some(existing) = existing {
                return Ok((existing, false));
            }
        }
        let next: i32 =
            db::query!("SELECT (COALESCE(MAX(number), 0) + 1)::INT FROM builds WHERE project_id = {project_id}")
                .scalar()
                .await?
                .unwrap_or(1);
        let build = create!(Build {
            pid: laravel::str::uuid7(),
            project_id: project_id,
            number: next,
            name: params.name.as_str(),
            nonce: params.nonce.clone(),
            commit_sha: params.commit.as_str(),
            branch: params.branch.as_str(),
            pr_number: params.pr_number,
            base_branch: base_branch.clone(),
            parent_commits: Json(parents.clone()),
            mode: params.mode.as_str(),
            subset: params.subset,
            shard_total: params.shard_total,
            config: config.clone(),
            environment: environment.as_str(),
            environment_info: environment_info.clone(),
            created_by_user_id: creator,
            base_build_id: None,
            conclusion: None,
            error: None,
            finalized_at: None,
            completed_at: None,
            superseded_by_build_id: None,
            forge_check_id: None,
            error_code: None,
            group_depth: None,
            manifest_same_as_build_id: None,
            empty_reason: None,
            covered_by_build_id: None,
        })
        .await?;
        Ok((build, true))
    })
    .await;
    let (mut build, new) = match made {
        Ok(made) => made,
        Err(e) => return server(e),
    };
    // The checkout was shallow (`environment_info.shallow`, which a server from before it stores and ignores): the
    // history stops where the clone does (`builds.history_shallow`). Any shard's checkout, and a retry, can say so.
    let shallow = params.environment_info.as_ref().and_then(|e| e.get("shallow")).and_then(serde_json::Value::as_bool);
    if shallow == Some(true) {
        let id = build.id;
        let marked = db::query!("UPDATE builds SET history_shallow = true WHERE id = {id} AND NOT history_shallow");
        if let Err(e) = marked.update().await {
            return server(e);
        }
    }
    if !new {
        return super::reruns::reopen(build, params.ci_job.as_ref()).await.or_else(server);
    }
    // Warnings the CLI prints when the build is created: a ci_mode the file can't loosen, a build from another
    // repository than the project's.
    // The file was validated above, so it parses; were it not to, the build says so rather than drop it.
    let mut warnings = match BuildSettings::new(project, &build) {
        Ok(settings) => settings.config_warnings(),
        Err(invalid) => vec![invalid.to_string()],
    };
    if let Some(w) = repository_warning(project, &build) {
        warnings.push(w);
    }
    if !warnings.is_empty() {
        let warnings = serde_json::json!(warnings);
        if let Err(e) = update!(build { warnings }).await {
            return server(e);
        }
    }
    Ok(build)
}

/// A CI build whose repository (as its CI named it) isn't the one the project links to: usually a project token copied
/// into another repository's CI.
fn repository_warning(project: &Project, build: &Build) -> Option<String> {
    let linked = crate::forge::Repository::parse(project.repository_url.as_deref()?)?;
    let seen = crate::forge::Repository::parse(build.environment_info.get("repository_url")?.as_str()?)?;
    (!seen.url.eq_ignore_ascii_case(&linked.url)).then(|| {
        format!(
            "this build came from {} but the project is linked to {}: check that the token belongs to this repository's project",
            seen.url, linked.url
        )
    })
}

/// Where a build stands, in one word, as the web app's badge and the check read it: `receiving`, `processing`,
/// `failed`, `timed_out`, `unchanged`, `baseline` (a suite's first build, with nothing to compare against), `approved` (its
/// changes, once reviewed or approved for it), `rejected`, `superseded`, `closed` or `needs_review`. `conclusion` keeps
/// what the comparison found ("changes" stays "changes" once approved).
#[must_use]
pub fn result(build: &Build) -> &'static str {
    match (build.state.as_str(), build.conclusion.as_deref(), build.review_state.as_str()) {
        ("failed", ..) if shown_state(build) == "timed_out" => "timed_out",
        ("failed", ..) | ("completed", Some("failed"), _) => "failed",
        ("completed", Some("unchanged") | None, _) => "unchanged",
        ("completed", _, "auto_approved") if build.base_build_id.is_none() => "baseline",
        ("completed", _, "approved" | "auto_approved") => "approved",
        ("completed", _, "rejected") => "rejected",
        ("completed", _, "superseded") => "superseded",
        ("completed", _, "closed") => "closed",
        ("completed", ..) => "needs_review",
        ("receiving", ..) => "receiving",
        _ => "processing",
    }
}

/// Whether CI should treat the build as passing under the project's CI mode. `None` while it's still running or (in
/// `wait` mode) waiting for review.
#[must_use]
pub fn passed(build: &Build, ci_mode: &str) -> Option<bool> {
    if build.state == "failed" {
        return Some(false);
    }
    if build.state != "completed" {
        return None;
    }
    match build.conclusion.as_deref() {
        Some("failed") => Some(false),
        Some("unchanged") | None => Some(true),
        _ => match (ci_mode, build.review_state.as_str()) {
            (_, "approved" | "auto_approved") => Some(true),
            (_, "rejected") => Some(false),
            ("strict", _) => Some(false),
            ("wait", _) => None,
            _ => Some(true),
        },
    }
}

/// Whether the build can be reviewed now (it has finished comparing).
#[must_use]
pub fn reviewable(build: &Build) -> bool {
    build.state == "completed"
}

#[must_use]
pub fn stats(build: &Build) -> Stats {
    serde_json::from_value(build.stats.clone()).unwrap_or_default()
}

/// Whether this build waits for a review in a person's waiting lists: a CI build's pending changes wait for everyone,
/// a local build's only for the person whose run it was (never for a project token, `user` None).
#[must_use]
pub fn waits_for(build: &Build, user: Option<i64>) -> bool {
    build.review_state == "pending" && (build.mode != "local" || (user.is_some() && build.created_by_user_id == user))
}

/// Let the build finish with no snapshots of its own, and say why ("inputs unchanged"). Only while it's receiving.
///
/// # Errors
/// `Invalid` for a reason that's empty or longer than [`EMPTY_REASON_MAX`] characters.
pub async fn allow_empty_because(mut build: Build, reason: &str) -> Outcome<Build> {
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > EMPTY_REASON_MAX {
        return invalid(format!("empty_reason must be 1 to {EMPTY_REASON_MAX} characters, like \"inputs unchanged\""));
    }
    if build.state != "receiving" {
        return Ok(build);
    }
    let empty_reason = Some(reason.to_string());
    if let Err(e) = update!(build { allow_empty: true, empty_reason }).await {
        return server(e);
    }
    Ok(build)
}

/// Why a build takes nothing more (`what`: "snapshots", "files"), for a client still sending to it. A build that
/// timed out or was closed by its CI job says so, and what to do: an upload that came too late isn't lost quietly.
#[must_use]
pub fn not_receiving(build: &Build, what: &str) -> String {
    let n = build.number;
    match build.error_code.as_deref() {
        Some(super::processing::TIMED_OUT) => format!(
            "build {n} timed out (nothing arrived for its project's receive timeout) and was closed, so it takes no \
             more {what}: re-run the CI job to send a new build"
        ),
        Some(super::processing::ABORTED) => format!(
            "build {n} was closed because its CI job reported a failure, so it takes no more {what}: re-run the CI \
             job to send a new build"
        ),
        _ => format!("build {n} is {}, not receiving {what}", build.state),
    }
}

/// Mark a shard finished. Returns the build, now `processing` when every shard has finished.
///
/// # Errors
/// `Invalid` for a shard outside the build.
pub async fn finalize_shard(build: Build, shard: Option<i32>, allow_empty: bool) -> Outcome<Build> {
    if build.state != "receiving" {
        return Ok(build);
    }
    let shard = shard.unwrap_or(0);
    if shard < 0 || shard >= build.shard_total {
        return invalid(format!("shard {shard} is outside 0..{}", build.shard_total));
    }
    let id = build.id;
    let result = async {
        // Any shard can say the build may be empty.
        if allow_empty && !build.allow_empty {
            db::query!("UPDATE builds SET allow_empty = true WHERE id = {id}").update().await?;
        }
        let shard_json = serde_json::json!([shard]);
        db::query!(
            "UPDATE builds SET shards_finalized = shards_finalized || {shard_json}, updated_at = now() \
             WHERE id = {id} AND NOT (shards_finalized @> {shard_json})"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE builds SET state = 'processing', finalized_at = now(), updated_at = now() \
             WHERE id = {id} AND state = 'receiving' AND jsonb_array_length(shards_finalized) >= shard_total"
        )
        .update()
        .await?;
        Build::find_or_fail(id).await
    }
    .await;
    result.or_else(server)
}

/// Where the build ran, as someone outside the organization may see it on a public project: the CI provider and the
/// links to the job and the repository, never a local run's user name or machine.
#[must_use]
pub fn environment_info_for(build: &Build, member: bool) -> serde_json::Value {
    let info = build.environment_info.clone();
    if member {
        return info;
    }
    let keep = ["provider", "job_url", "repository_url"];
    match info {
        serde_json::Value::Object(map) => {
            serde_json::Value::Object(map.into_iter().filter(|(k, _)| keep.contains(&k.as_str())).collect())
        }
        _ => serde_json::Value::Null,
    }
}

/// A project's build by number (`8` or `#8`) or id.
///
/// # Errors
/// On a database error.
pub async fn find_by_ref(project_id: i64, reference: &str) -> laravel::Result<Option<Build>> {
    if let Ok(number) = reference.trim_start_matches('#').parse::<i32>() {
        return Build::query().filter(Build::project_id.eq(project_id) & Build::number.eq(number)).first().await;
    }
    let Ok(pid) = laravel::str::Uuid::parse_str(reference) else { return Ok(None) };
    Build::query().filter(Build::project_id.eq(project_id) & Build::pid.eq(pid)).first().await
}

/// A project's newest builds, newest first: of one branch, and only those waiting for a review, when asked.
///
/// # Errors
/// On a database error.
pub async fn recent(project_id: i64, branch: Option<&str>, waiting: bool, limit: u64) -> laravel::Result<Vec<Build>> {
    recent_in_state(project_id, branch, waiting, None, limit).await
}

/// What a build is, as lists filter and label it: its state, except that a failed build that timed out
/// (`processing::TIMED_OUT`) is `timed_out`, not `failed`.
#[must_use]
pub fn shown_state(build: &Build) -> &str {
    if build.state == "failed" && build.error_code.as_deref() == Some(super::processing::TIMED_OUT) {
        "timed_out"
    } else {
        build.state.as_str()
    }
}

/// [`recent`], only builds in `state` ([`shown_state`]'s names: `failed` leaves out the builds that timed out).
///
/// # Errors
/// On a database error.
pub async fn recent_in_state(
    project_id: i64,
    branch: Option<&str>,
    waiting: bool,
    state: Option<&str>,
    limit: u64,
) -> laravel::Result<Vec<Build>> {
    use super::processing::TIMED_OUT;
    let mut q = Build::query().filter(Build::project_id.eq(project_id));
    match state {
        None => {}
        Some("timed_out") => q = q.filter(Build::state.eq("failed") & Build::error_code.eq(TIMED_OUT)),
        Some("failed") => {
            q = q.filter(Build::state.eq("failed") & (Build::error_code.is_null() | Build::error_code.ne(TIMED_OUT)));
        }
        Some(other) => q = q.filter(Build::state.eq(other)),
    }
    if let Some(branch) = branch {
        q = q.filter(Build::branch.eq(branch));
    }
    if waiting {
        q = q.filter(Build::review_state.eq("pending"));
    }
    if !waiting {
        return q.order_by(Build::id.desc()).limit(limit).get().await;
    }
    // Replaced builds are left out after reading, so read on, a page at a time, until `limit` are left.
    let mut out = Vec::new();
    let mut before = i64::MAX;
    loop {
        let page = q.clone().filter(Build::id.lt(before)).order_by(Build::id.desc()).limit(limit).get().await?;
        let Some(last) = page.last().map(|b| b.id) else { return Ok(out) };
        let full = page.len() as u64 == limit;
        let gone = super::waiting::replaced(&page).await?;
        out.extend(page.into_iter().filter(|b| !gone.contains(&b.id)));
        if out.len() as u64 >= limit || !full {
            out.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            return Ok(out);
        }
        before = last;
    }
}

/// The build once it can be reviewed: straight after a run it may still be comparing, so it's waited for up to
/// `timeout`.
///
/// # Errors
/// `Ok(Err(message))` for a build that isn't finalized, failed, or is still comparing at the deadline; `Err` on a
/// database error.
pub async fn wait_until_reviewable(
    build: Build,
    timeout: std::time::Duration,
) -> laravel::Result<Result<Build, String>> {
    let deadline = std::time::Instant::now() + timeout;
    let mut build = build;
    loop {
        match build.state.as_str() {
            "completed" => return Ok(Ok(build)),
            "receiving" => {
                return Ok(Err(format!(
                    "build {} isn't finalized yet: run `visualci build finalize` first",
                    build.number
                )));
            }
            "failed" => return Ok(Err(format!("build {} failed, so it can't be reviewed", build.number))),
            _ if std::time::Instant::now() >= deadline => {
                return Ok(Err(format!("build {} is still comparing; try again in a moment", build.number)));
            }
            _ => {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                build = Build::find_or_fail(build.id).await?;
            }
        }
    }
}

pub use super::closing::{CLOSED_BRANCH_DELETED, CLOSED_MERGED, CLOSED_PULL_REQUEST, close_branch, reopen_branch};
