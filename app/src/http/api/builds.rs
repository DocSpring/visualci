//! Builds over the CI API: create, register snapshots (with upload URLs for new files), finalize, and show.

use axum::response::Response;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};

use super::{ApiError, ApiProject, Body};
use crate::auth::{Principal, Via};
use crate::domain::boxed;
use crate::domain::build_settings::BuildSettings;
use crate::domain::builds::{self as domain, CreateParams, Stats};
use crate::domain::snapshots::SnapshotParams;
use crate::models::{Build, Organization, Project};
use crate::storage::BlobStore;

pub fn routes(route: &mut Router) {
    route.post("/v1/builds", create);
    route.get("/v1/builds/{pid}", show);
    route.post("/v1/builds/{pid}/snapshots", add_snapshots);
    route.post("/v1/builds/{pid}/finalize", finalize);
    route.post("/v1/builds/{pid}/abort", abort);
    route.post("/v1/builds/{pid}/alive", alive);
    route.post("/v1/builds/{pid}/groups", check_groups);
    route.post("/v1/builds/{pid}/bundles", declare_bundle);
    route.post("/v1/builds/{pid}/bundles/{bundle}/complete", complete_bundle);
    route.post("/v1/builds/{pid}/compare", compare);
    route.get("/v1/builds/{pid}/snapshots", list_snapshots);
}

/// The renderer version documents are drawn with: part of the render cache key (`VISUALCI_RENDERER_VERSION`, required).
#[must_use]
pub fn renderer_version() -> String {
    laravel::config().section::<crate::config::Renderer>().version.clone()
}

/// The web app's address, for links (`APP_URL`).
#[must_use]
pub fn app_url() -> String {
    laravel::config().app.url.trim_end_matches('/').to_string()
}

/// A build as the CI API answers it.
#[derive(Debug, Serialize)]
pub struct BuildResponse {
    pub id: Uuid,
    pub number: i32,
    pub project: String,
    pub state: String,
    pub review_state: String,
    pub conclusion: Option<String>,
    pub ci_mode: String,
    /// Whether CI should pass, under the project's CI mode. `null` while running (or waiting for review in `wait`
    /// mode).
    pub passed: Option<bool>,
    pub stats: Stats,
    pub error: Option<String>,
    /// What kind of failure, for a client to act on: `timed_out` (nothing arrived for the project's receive timeout),
    /// `aborted` (its CI job closed it), `out_of_credits`, `config_invalid`, `bundle_refused`; null otherwise.
    pub error_code: Option<String>,
    pub url: String,
    /// Things to point out about the build's settings: a ci_mode visualci.yml can't loosen, ignore rules that
    /// matched nothing.
    pub warnings: Vec<String>,
    /// Whether it has finished comparing and can be reviewed.
    pub reviewable: bool,
    /// Set when the build can't be compared because its organization is out of credits.
    pub blocked: Option<serde_json::Value>,
}

impl BuildResponse {
    #[must_use]
    pub fn new(build: &Build, project: &Project, organization: &Organization) -> Self {
        let settings = BuildSettings::shown(project, build);
        Self {
            id: build.pid,
            number: build.number,
            project: format!("{}/{}", organization.slug, project.slug),
            state: build.state.clone(),
            review_state: build.review_state.clone(),
            conclusion: build.conclusion.clone(),
            ci_mode: settings.ci_mode().to_string(),
            passed: domain::passed(build, settings.ci_mode()),
            stats: domain::stats(build),
            error: build.error.clone(),
            error_code: build.error_code.clone(),
            url: format!("{}/{}/{}/builds/{}", app_url(), organization.slug, project.slug, build.number),
            warnings: crate::domain::build_settings::warnings_of(project, build),
            reviewable: domain::reviewable(build),
            blocked: None,
        }
    }
}

impl BuildResponse {
    /// The response with `blocked` filled in: for a build stopped for credits, and for one still receiving files while
    /// its organization has none. A stopped build whose organization has credits again says so.
    ///
    /// # Errors
    /// On a database error.
    pub async fn with_blocked(
        mut self,
        build: &Build,
        project: &Project,
        organization: &Organization,
    ) -> laravel::Result<Self> {
        use crate::domain::{credits, processing::OUT_OF_CREDITS};
        let stopped = build.error_code.as_deref() == Some(OUT_OF_CREDITS);
        if !stopped && build.state != "receiving" {
            return Ok(self);
        }
        self.blocked = match credits::blocked(organization, &app_url(), Some(credits::Spender::of(project))).await? {
            Some(b) => Some(b),
            None if stopped => Some(serde_json::json!({
                "reason": OUT_OF_CREDITS,
                "resolved": true,
                "message": format!("{} has VisualCI credits again. Run CI again to compare this commit.", organization.name),
            })),
            None => None,
        };
        Ok(self)
    }
}

fn respond<T: Serialize>(result: Result<T, ApiError>) -> Response {
    match result {
        Ok(body) => axum::response::IntoResponse::into_response(axum::Json(body)),
        Err(e) => axum::response::IntoResponse::into_response(e),
    }
}

/// The project's build with this id.
async fn own_build(project: &Project, pid: Uuid) -> Result<Build, ApiError> {
    Build::query()
        .filter(Build::pid.eq(pid) & Build::project_id.eq(project.id))
        .first()
        .await?
        .ok_or_else(ApiError::not_found)
}

/// `POST /api/v1/builds`.
pub async fn create(auth: Result<ApiProject, ApiError>, Body(params): Body<CreateParams>) -> Response {
    respond(
        async {
            let ApiProject { project, organization, principal } = auth?;
            // A person's token: the build is theirs (a local one waits for review in their lists only).
            let creator = match &principal {
                Principal::User { user, via: Via::Token { .. } } => Some(user.id),
                _ => None,
            };
            // The project's earlier builds that stopped arriving are given up on now (also every few minutes by the expiry
            // task), so they don't sit "receiving" beside this one.
            crate::domain::processing::expire_abandoned(Some(project.id)).await?;
            let build = domain::create(&project, &params, creator).await.map_err(ApiError::from)?;
            crate::live::tell(project.id, Some(build.id)).await;
            Ok(BuildResponse::new(&build, &project, &organization)
                .with_blocked(&build, &project, &organization)
                .await?)
        }
        .await,
    )
}

/// `GET /api/v1/builds/{pid}`.
pub async fn show(auth: Result<ApiProject, ApiError>, Params(pid): Params<Uuid>) -> Response {
    respond(
        async {
            let ApiProject { project, organization, .. } = auth?;
            let build = own_build(&project, pid).await?;
            Ok(BuildResponse::new(&build, &project, &organization)
                .with_blocked(&build, &project, &organization)
                .await?)
        }
        .await,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotsParams {
    snapshots: Vec<SnapshotParams>,
}

#[derive(Debug, Serialize)]
struct SnapshotUpload {
    name: String,
    platform: String,
    /// PUT the file here, with this content type. `null` when the server already has it.
    upload_url: Option<String>,
    content_type: String,
}

#[derive(Debug, Serialize)]
struct SnapshotsResponse {
    snapshots: Vec<SnapshotUpload>,
}

/// `POST /api/v1/builds/{pid}/snapshots`: register up to 1000 snapshots, with an upload URL for each new file. Each
/// names its file's SHA-256, with its fingerprint or without it (sc-8999): published CLIs send it, and newer ones send
/// only the hash for images, which the server fingerprints itself.
pub async fn add_snapshots(
    auth: Result<ApiProject, ApiError>,
    Params(pid): Params<Uuid>,
    Body(params): Body<SnapshotsParams>,
) -> Response {
    respond(
        async {
            let ApiProject { project, .. } = auth?;
            if params.snapshots.len() > 1000 {
                return Err(ApiError::bad_request("send at most 1000 snapshots per request"));
            }
            let store = BlobStore::current().await?;
            let build = own_build(&project, pid).await?;
            if build.state != "receiving" {
                return Err(ApiError::bad_request(crate::domain::builds::not_receiving(&build, "snapshots")));
            }
            let settings = BuildSettings::new(&project, &build).map_err(|e| ApiError::bad_request(e.to_string()))?;
            let version = renderer_version();
            // Every snapshot is checked before any is written.
            for p in &params.snapshots {
                p.validate().map_err(ApiError::bad_request)?;
            }
            // All of them at once: the same few statements for 1 snapshot or 1000 (sc-8999).
            let registered = crate::domain::snapshots::register_all(&build, &settings, &version, &params.snapshots)
                .await?
                .map_err(ApiError::conflict)?;
            let mut snapshots = Vec::with_capacity(registered.len());
            for (r, p) in registered.into_iter().zip(&params.snapshots) {
                snapshots.push(SnapshotUpload {
                    upload_url: if r.needs_upload { Some(store.upload_url(&p.sha256)?) } else { None },
                    name: r.name,
                    platform: r.platform,
                    content_type: p.content_type.clone(),
                });
            }
            Ok(SnapshotsResponse { snapshots })
        }
        .await,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleParams {
    files: Vec<crate::domain::bundles::Declared>,
    compressed_size: u64,
}

#[derive(Debug, Serialize)]
struct BundleResponse {
    id: Uuid,
    upload_url: String,
}

fn refused(r: crate::domain::bundles::Refused) -> ApiError {
    match r {
        crate::domain::bundles::Refused::Invalid(m) => ApiError::bad_request(m),
        crate::domain::bundles::Refused::Conflict(m) => ApiError::conflict(m),
    }
}

/// `POST /api/v1/builds/{pid}/bundles` (sc-8868): declare a bundle of new files (each file's SHA-256 and size, and
/// the bundle's compressed size), and get one URL to PUT it to, signed for exactly that size, for minutes. Each file
/// must be one this build's snapshots registered. `docs/design-storage.md` has the rest.
pub async fn declare_bundle(
    auth: Result<ApiProject, ApiError>,
    Params(pid): Params<Uuid>,
    Body(params): Body<BundleParams>,
) -> Response {
    respond(
        async {
            let ApiProject { project, .. } = auth?;
            let store = BlobStore::current().await?;
            let build = own_build(&project, pid).await?;
            if build.state != "receiving" {
                return Err(ApiError::bad_request(crate::domain::builds::not_receiving(&build, "files")));
            }
            let bundle = crate::domain::bundles::declare(&build, &params.files, params.compressed_size)
                .await?
                .map_err(refused)?;
            Ok(BundleResponse { id: bundle.pid, upload_url: crate::domain::bundles::upload_url(&store, &bundle) })
        }
        .await,
    )
}

#[derive(Debug, Serialize)]
struct CompletedResponse {
    id: Uuid,
    state: String,
}

/// `POST /api/v1/builds/{pid}/bundles/{bundle}/complete`: the bundle is uploaded. It's checked and unpacked by a job;
/// the build waits for it once finalized, and fails with the reason if it's refused. Completing it again answers with
/// its state (a retry); an expired bundle is refused with 409.
pub async fn complete_bundle(
    auth: Result<ApiProject, ApiError>,
    Params((pid, bundle_pid)): Params<(Uuid, Uuid)>,
) -> Response {
    respond(
        async {
            let ApiProject { project, .. } = auth?;
            let store = BlobStore::current().await?;
            let build = own_build(&project, pid).await?;
            let bundle = crate::models::BundleUpload::query()
                .filter(crate::models::BundleUpload::pid.eq(bundle_pid))
                .filter(crate::models::BundleUpload::build_id.eq(build.id))
                .first()
                .await?
                .ok_or_else(ApiError::not_found)?;
            let state = crate::domain::bundles::complete(&bundle, &store).await?.map_err(refused)?;
            Ok(CompletedResponse { id: bundle.pid, state })
        }
        .await,
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FinalizeParams {
    #[serde(default, deserialize_with = "crate::domain::lenient::optional")]
    shard: Option<i32>,
    /// The build may have no snapshots on purpose; otherwise one that was sent none fails.
    #[serde(default)]
    allow_empty: bool,
    /// Why it has none ("inputs unchanged"): implies allow_empty, and shows in the build's summary.
    #[serde(default)]
    empty_reason: Option<String>,
}

/// `POST /api/v1/builds/{pid}/finalize`: a shard (or the build) has sent everything. An empty body is allowed.
pub async fn finalize(
    auth: Result<ApiProject, ApiError>,
    Params(pid): Params<Uuid>,
    body: axum::body::Bytes,
) -> Response {
    respond(
        async {
            let ApiProject { project, organization, .. } = auth?;
            let build = own_build(&project, pid).await?;
            let params: FinalizeParams = if body.iter().all(u8::is_ascii_whitespace) {
                FinalizeParams::default()
            } else {
                serde_json::from_slice(&body).map_err(|e| ApiError::unreadable(&e))?
            };
            let build = match params.empty_reason.as_deref() {
                Some(reason) => domain::allow_empty_because(build, reason).await.map_err(ApiError::from)?,
                None => build,
            };
            let was_receiving = build.state == "receiving";
            let allow_empty = params.allow_empty || params.empty_reason.is_some();
            // The steps that can process the build (a sync queue, in tests, runs it inside this request) are built in
            // frames of their own ([`boxed`]), so this one stays small.
            let build =
                boxed(|| domain::finalize_shard(build, params.shard, allow_empty)).await.map_err(ApiError::from)?;
            let build = if was_receiving {
                boxed(|| crate::domain::processing::stop_if_out_of_credits_without_reloading(build)).await?
            } else {
                build
            };
            if was_receiving && build.state == "processing" {
                // An empty rerun whose suite's earlier build was never finalized, or a skipped build whose branch's
                // previous build was left unfinished, finalizes that build: it's processed first (`reruns::adopt`).
                if let Some(adopted) = boxed(|| crate::domain::reruns::adopt(&build)).await? {
                    if crate::domain::reruns::ready(build.id, adopted).await? {
                        boxed(|| {
                            crate::jobs::process_build::ProcessBuild { build_id: adopted }.dispatch().into_future()
                        })
                        .await?;
                    }
                    crate::domain::reruns::started(build.id).await?;
                }
                crate::live::tell(project.id, Some(build.id)).await;
                boxed(|| crate::jobs::process_build::ProcessBuild { build_id: build.id }.dispatch().into_future())
                    .await?;
            } else if was_receiving && build.state == "failed" {
                boxed(|| crate::events::BuildChanged { build_id: build.id }.dispatch().into_future()).await?;
            }
            // The job may have run already (a synchronous queue): answer with the build as it is now.
            let build = Build::find(build.id).await?.unwrap_or(build);
            Ok(BuildResponse::new(&build, &project, &organization)
                .with_blocked(&build, &project, &organization)
                .await?)
        }
        .await,
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AbortParams {
    /// Why the CI job stopped ("uploading snapshots failed: 409 Conflict"), shown with the build.
    #[serde(default)]
    message: Option<String>,
}

/// `POST /api/v1/builds/{pid}/abort`: the CI job sending the build failed, so it won't finalize. A build still
/// receiving fails at once (`processing::abort`), saying so with the job's message; one already processing, completed
/// or failed is left as it is, so calling it again is safe. An empty body is allowed. The response is the build.
pub async fn abort(auth: Result<ApiProject, ApiError>, Params(pid): Params<Uuid>, body: axum::body::Bytes) -> Response {
    respond(
        async {
            let ApiProject { project, organization, .. } = auth?;
            let build = own_build(&project, pid).await?;
            let params: AbortParams = if body.iter().all(u8::is_ascii_whitespace) {
                AbortParams::default()
            } else {
                serde_json::from_slice(&body).map_err(|e| ApiError::unreadable(&e))?
            };
            let build = boxed(|| crate::domain::processing::abort(build.id, params.message.as_deref())).await?;
            Ok(BuildResponse::new(&build, &project, &organization)
                .with_blocked(&build, &project, &organization)
                .await?)
        }
        .await,
    )
}

/// `POST /api/v1/builds/{pid}/alive`: the CI job is still working on the build without sending anything yet (`visualci
/// test` while its tests run), so it isn't timed out meanwhile: a receiving build's clock starts again. Anything
/// else is left as it is. The response is the build.
pub async fn alive(auth: Result<ApiProject, ApiError>, Params(pid): Params<Uuid>) -> Response {
    respond(
        async {
            let ApiProject { project, organization, .. } = auth?;
            let build = own_build(&project, pid).await?;
            let build = boxed(|| crate::domain::processing::keep_alive(build.id)).await?;
            Ok(BuildResponse::new(&build, &project, &organization)
                .with_blocked(&build, &project, &organization)
                .await?)
        }
        .await,
    )
}

/// `POST /api/v1/builds/{pid}/groups`: large suites (sc-8868) send the run's manifest hash and one hash per group of
/// names before any files. The answer says which groups the client must send; the rest are carried forward from their
/// baselines (or read from the build that holds them) when the build processes.
pub async fn check_groups(
    auth: Result<ApiProject, ApiError>,
    Params(pid): Params<Uuid>,
    Body(params): Body<crate::domain::groups::CheckParams>,
) -> Response {
    respond(
        async {
            let ApiProject { project, .. } = auth?;
            let build = own_build(&project, pid).await?;
            crate::domain::groups::check(&build, &project, &params).await?.map_err(ApiError::bad_request)
        }
        .await,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompareParams {
    /// The snapshots to compare now, by name (and platform).
    snapshots: Vec<CompareTarget>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareTarget {
    name: String,
    #[serde(default)]
    platform: String,
}

/// How long an early comparison waits for another one of the same build (a local run's parallel tests) or its
/// processing, before it answers 429 to be asked again.
const COMPARE_WAIT_SECONDS: i64 = 20;

/// How many compare requests one web process runs at once (`VISUALCI_COMPARE_CONCURRENCY`). Each downloads and diffs
/// files in the request (a few files of up to 64 MiB in flight, a diff holding both sides): with no bound across
/// builds, a handful of local runs comparing at once could pass a web pod's memory (sc-10076).
fn compare_slots() -> &'static tokio::sync::Semaphore {
    static SLOTS: std::sync::LazyLock<tokio::sync::Semaphore> = std::sync::LazyLock::new(|| {
        let n = laravel::config().section::<crate::config::Processing>().compare_concurrency;
        tokio::sync::Semaphore::new(n.max(1))
    });
    &SLOTS
}

/// How long a compare request waits for a slot before it's answered 429: queued briefly rather than refused, inside the
/// request's 30 seconds with the build's own lock wait ([`COMPARE_WAIT_SECONDS`]) and the comparison after it.
const COMPARE_SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// How long the 429 asks the client to wait (`Retry-After`). The CLI tries ten times (nine waits), so a run rides out
/// about three minutes of a full server (8 s queued each try, 10 s or more between tries, with jitter) before it fails.
const COMPARE_RETRY_SECS: u64 = 10;

/// A slot in `slots`, waiting at most `wait`; `None` when none came free.
async fn compare_slot(
    slots: &tokio::sync::Semaphore,
    wait: std::time::Duration,
) -> Option<tokio::sync::SemaphorePermit<'_>> {
    tokio::time::timeout(wait, slots.acquire()).await.ok()?.ok()
}

#[cfg(test)]
mod compare_slot_tests {
    use super::*;

    /// Two compare requests run at once; a third waits, and is answered busy if neither ends in time.
    #[test]
    fn a_third_compare_waits_then_is_refused() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("a runtime");
        rt.block_on(async {
            let slots = tokio::sync::Semaphore::new(2);
            let wait = std::time::Duration::from_millis(50);
            let first = compare_slot(&slots, wait).await;
            let second = compare_slot(&slots, wait).await;
            assert!(first.is_some() && second.is_some());
            assert!(compare_slot(&slots, wait).await.is_none(), "a third is refused while two run");
            drop(first);
            assert!(compare_slot(&slots, wait).await.is_some(), "and gets in once one ends");
        });
    }
}

/// `POST /api/v1/builds/{pid}/compare`: compare some snapshots of a build that's still receiving, for a local run that
/// checks each test as it goes. Each comes back with its state: `pending` while its file is missing or its PDF is
/// rendering (ask again), `unchanged`, `changed`, `added`, `ignored` or `failed`.
pub async fn compare(
    auth: Result<ApiProject, ApiError>,
    Params(pid): Params<Uuid>,
    Body(params): Body<CompareParams>,
) -> Response {
    respond(
        async {
            let ApiProject { project, organization, .. } = auth?;
            let store = BlobStore::current().await?;
            let build = own_build(&project, pid).await?;
            if params.snapshots.len() > 200 {
                return Err(ApiError::bad_request("at most 200 snapshots per request"));
            }
            let wanted: Vec<(String, String)> = params.snapshots.into_iter().map(|t| (t.name, t.platform)).collect();
            let version = renderer_version();
            let busy = |message: &str| {
                ApiError::too_many_requests(format!("{message}; ask again in {COMPARE_RETRY_SECS} seconds"))
                    .retry_after(COMPARE_RETRY_SECS)
            };
            // Under the build's processing lock and outside any transaction: the comparisons' downloads and diffs hold
            // no database connection or row locks (uploads register the same blobs meanwhile). Then a few comparisons
            // at a time per web process, whatever builds they're for: each holds files and diffs in memory. The slot
            // is taken inside the lock, so a request waiting for its build holds none. Either wait running out is a
            // 429, which the CLI asks again after by itself: a busy server never fails a run.
            let compared = crate::domain::processing::exclusive(build.id, COMPARE_WAIT_SECONDS, || async {
                let Some(_slot) = compare_slot(compare_slots(), COMPARE_SLOT_WAIT).await else { return Ok(None) };
                let build = Build::find_or_fail(build.id).await?;
                crate::domain::processing::compare_now(&build, &store, &version, &wanted).await.map(Some)
            })
            .await
            .map_err(|e| {
                if e.is::<laravel::cache::LockTimeout>() {
                    busy("the build is busy comparing other snapshots")
                } else {
                    e.into()
                }
            })?
            .ok_or_else(|| busy("the server is busy comparing other snapshots"))?
            .map_err(ApiError::bad_request)?;
            let missing: Vec<&str> = wanted
                .iter()
                .filter(|(n, p)| !compared.iter().any(|s| &s.name == n && &s.platform == p))
                .map(|(n, _)| n.as_str())
                .collect();
            if !missing.is_empty() {
                return Err(ApiError::bad_request(format!("not in build {}: {}", build.number, missing.join(", "))));
            }
            let build_url = format!("{}/{}/{}/builds/{}", app_url(), organization.slug, project.slug, build.number);
            let list: Vec<serde_json::Value> = compared
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "name": s.name, "platform": s.platform, "state": s.state, "environment": s.environment,
                        "matched_environment": s.matched_environment, "error": s.error,
                        "url": format!("{build_url}/snapshots/{}", s.pid),
                    })
                })
                .collect();
            Ok(serde_json::json!({ "snapshots": list }))
        }
        .await,
    )
}

#[derive(Debug, Default, Deserialize)]
pub struct SnapshotFilter {
    /// A state, or `changes` for changed, added and removed.
    state: Option<String>,
}

#[derive(Debug, Serialize)]
struct SnapshotSummary {
    id: Uuid,
    name: String,
    platform: String,
    kind: String,
    state: String,
    review: Option<String>,
    error: Option<String>,
}

/// `GET /api/v1/builds/{pid}/snapshots?state=`: every snapshot of the build, its own and those it reads from earlier
/// builds.
pub async fn list_snapshots(
    auth: Result<ApiProject, ApiError>,
    Params(pid): Params<Uuid>,
    filter: axum::extract::Query<SnapshotFilter>,
) -> Response {
    respond(
        async {
            let ApiProject { project, .. } = auth?;
            let build = own_build(&project, pid).await?;
            let state = filter.0.state;
            let list: Vec<SnapshotSummary> = crate::domain::snapshots::of_build(build.id)
                .await?
                .into_iter()
                .filter(|s| {
                    state
                        .as_deref()
                        .is_none_or(|st| st == s.state || (st == "changes" && crate::domain::snapshots::is_change(s)))
                })
                .map(|s| SnapshotSummary {
                    id: s.pid,
                    name: s.name,
                    platform: s.platform,
                    kind: s.kind,
                    state: s.state,
                    review: s.review,
                    error: s.error,
                })
                .collect();
            Ok(serde_json::json!({ "snapshots": list }))
        }
        .await,
    )
}
