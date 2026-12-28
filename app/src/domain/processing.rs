//! Processing a finalized build: confirm its uploads, wait for its renders, compare each snapshot with its baseline,
//! carry forward or source what it didn't send, conclude, and charge.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db;
use laravel::model::update;
use visualci_core::manifest::{self, Entry};

use super::baselines::{self, Resolved};
use super::boxed;
use super::build_settings::{BuildSettings, CONFIG_INVALID, ConfigInvalid};
use super::builds::{
    CREDITS_PER_GROUP_CHECK, CREDITS_PER_IMAGE_DIFF, CREDITS_PER_RENDERED_PAGE, CREDITS_PER_SNAPSHOT_CHECK,
    CREDITS_PER_TEXT_DIFF, EMPTY_BUILD, Stats,
};
use super::compare::{compare, mark_failed, record_config_change};
use super::credits::{self, Spender};
use super::groups::{self, Candidate};
pub use super::run_marks::{RunMark, WORKER_DIED, note_run_start};
use super::run_marks::{died_key, died_message, running_key};
use super::snapshots::{CONFIG_PLATFORM, is_change, is_config_item};
use crate::events::{BuildStoppedForCredits, CreditsRanOut};
use crate::models::{Build, Organization, Project, Render, Snapshot};
use crate::storage::BlobStore;

mod charging;
mod first_build;
mod lifecycle;
mod lock;
mod merges;

use charging::charge_locked;
pub use charging::{OUT_OF_CREDITS, Usage, charge, stop_if_out_of_credits, stop_if_out_of_credits_without_reloading};
pub use lifecycle::{
    ABORT_MESSAGE_MAX, ABORTED, GIVE_UP_AFTER_HOURS, LOCAL_FINISH_AFTER_MINUTES, LOCAL_IDLE, LOCAL_IDLE_DAYS,
    RESTART_AFTER_MINUTES, STOPPED, STUCK, Swept, TIMED_OUT, abort, aborted_error, close_for_ended_run,
    expire_abandoned, keep_alive, run_ended_error, stop, stopped_error, sweep, timed_out_error,
};
use lock::{AGAIN_MINUTES, again_key};
pub use lock::{GaveUp, HOLD_SECONDS, Hold, JOB_WAIT_SECONDS, RUNS, exclusive, exclusive_with, give_up, lock};
pub use merges::MERGE_WAIT_MINUTES;
pub use merges::waiting_base;
use merges::{FromMerges, approve_merged, from_merges, wait_for_base, wake_merge_builds, wake_waiting_on_base};

/// A local run the expiry finished keeps saying so.
pub const LOCAL_FINISHED: &str = "Local run, finished without `visualci build finalize`: nothing new arrived for an \
hour, so VisualCI compared what it had, as a subset (nothing counts as removed). `visualci test -- <command>` \
finalizes a run when it ends.";

/// What `ProcessBuild` does: charge what the build used so far, stop it when its organization is out of credits, and
/// otherwise process it as far as it can go ([`process`]) under [`exclusive`]. A failure fails the build. When another
/// run holds the build past [`JOB_WAIT_SECONDS`], that run processes it again when it's done, so a render that finished
/// during it isn't missed.
///
/// Its steps are built in frames of their own ([`boxed`]), as [`process`]'s are: a sync queue (tests) runs the builds
/// it starts (a previous build it adopts, the merge commit builds `finished` wakes) inside this one, so its frame is
/// on the stack once per nested run.
///
/// # Errors
/// On a database or queue error.
pub async fn run(build_id: i64, store: &BlobStore, renderer_version: &str) -> laravel::Result<()> {
    let id = build_id;
    let Some(build) = boxed(|| charge_before_run(id)).await? else {
        return Ok(());
    };
    if build.state == "failed" {
        boxed(|| drop_unneeded_renders(id)).await?;
        return boxed(|| finished(id, build.project_id)).await;
    }
    // A subset build whose branch's previous build of the suite went quiet while this one waited finalizes it now
    // (sc-9763), outside the build's lock: that build's processing may run at once, and its result reaches this one.
    if let Some(adopted) = boxed(|| super::reruns::adopt_on_branch(&build)).await? {
        boxed(|| super::reruns::start(id, adopted)).await?;
    }
    let result = boxed(|| process_exclusively(id, store, renderer_version)).await;
    boxed(|| after_run(id, build.project_id, result)).await
}

/// [`run`]'s first step: charge what the build has used so far ([`charge`] is its own short transaction), so the
/// organization's row is locked only while it's charged, and what's charged stays charged if the run fails. Then stop it
/// when its organization is out of credits. `None` when the build isn't processing.
async fn charge_before_run(id: i64) -> laravel::Result<Option<Build>> {
    let build = Build::find_or_fail(id).await?;
    if build.state != "processing" {
        return Ok(None);
    }
    boxed(|| charge(&build)).await?;
    // Out of credits part-way (a large build's pages): stop here rather than draw the rest. Outside any transaction,
    // so billing's listeners (an automatic reload charges the card) run on committed data.
    let build = Build::find_or_fail(id).await?;
    Ok(Some(boxed(|| stop_if_out_of_credits(build)).await?))
}

/// [`process`] the build under [`exclusive`]: whether it concluded. When another run holds it, leave a note and try
/// once more.
async fn process_exclusively(id: i64, store: &BlobStore, renderer_version: &str) -> laravel::Result<bool> {
    use laravel::time::ToSpan;
    let work = move || async move {
        let build = Build::find_or_fail(id).await?;
        if build.state != "processing" {
            return Ok(false);
        }
        // A build whose runs keep dying (out of memory) fails saying so, however its runs were queued (a retry, the
        // sweep, a render finishing), rather than kill another worker.
        // The marks are bookkeeping, best-effort: a cache error in them never decides the build's outcome.
        let (died, mark) = match note_run_start(id).await {
            Ok((died, mark)) => (died, Some(mark)),
            Err(e) => {
                tracing::warn!(build_id = id, error = %e, "noting a run's start failed: processing without its mark");
                (0, None)
            }
        };
        let end = |mark: Option<RunMark>, concluded: bool| async move {
            let Some(mark) = mark else { return };
            if let Err(e) = mark.end(concluded).await {
                tracing::warn!(build_id = id, error = %e, "clearing a run's mark failed");
            }
        };
        if died >= i64::from(RUNS) {
            end(mark, true).await;
            tracing::error!(build_id = id, died, "the build's runs kept dying (out of memory, or killed): failing it");
            boxed(|| fail_with(build, WORKER_DIED, died_message(died))).await?;
            return Ok(true);
        }
        let out = boxed(|| process(build, store, renderer_version)).await;
        if matches!(&out, Err(e) if super::outage::out_of_reach(e)) {
            if let Some(mark) = mark {
                mark.end_after_outage().await;
            }
            return out;
        }
        let concluded = match &out {
            Ok(done) => *done,
            Err(e) => !e.is::<super::shutdown::Stopped>(),
        };
        end(mark, concluded).await;
        out
    };
    let busy = |r: &laravel::Result<bool>| matches!(r, Err(e) if e.is::<laravel::cache::LockTimeout>());
    let mut result = boxed(|| exclusive(id, JOB_WAIT_SECONDS, work)).await;
    if busy(&result) {
        // Leave the note first, then try once more: either this run takes the build, or whoever holds it now finds
        // the note when it releases it.
        laravel::cache::put(&again_key(id), true, AGAIN_MINUTES.minutes()).await?;
        result = boxed(|| exclusive(id, 0, work)).await;
    }
    result
}

/// [`run`]'s last step, on how processing went: finish a concluded build, queue again one a shutdown stopped, leave
/// one the database's outage stopped to the queue's retries, and fail one that failed.
async fn after_run(id: i64, project_id: i64, result: laravel::Result<bool>) -> laravel::Result<()> {
    match result {
        Ok(true) => boxed(|| finished(id, project_id)).await?,
        Ok(false) => {
            tracing::debug!(build_id = id, "build waiting for renders, or a merged pull request's build");
            // Some of its snapshots may have been compared: its page shows the progress
            crate::live::tell(project_id, Some(id)).await;
        }
        Err(e) if e.is::<laravel::cache::LockTimeout>() => {
            tracing::info!(build_id = id, "another run is processing the build; it runs it again when it's done");
        }
        Err(e) if super::outage::out_of_reach(&e) => {
            // Not the build's fault: the queue tries the job again (`ProcessBuild`'s backoff), then the sweep.
            tracing::warn!(build_id = id, error = %e, "the database or store was out of reach; the build is tried again");
            return Err(e);
        }
        Err(e) if e.is::<super::shutdown::Stopped>() => {
            // The build's lock is released (`exclusive` has returned), so the next worker takes it straight away.
            tracing::info!(build_id = id, "stopped for a shutdown; queued the build again");
            Box::pin(crate::jobs::process_build::ProcessBuild { build_id: id }.dispatch().into_future()).await?;
        }
        Err(e) => {
            tracing::error!(build_id = id, error = %e, "processing a build failed");
            let error = Some(super::outage::build_failure_message(&e));
            if let Some(mut build) = Build::find(id).await? {
                update!(build { state: "failed", error }).await?;
            }
            Box::pin(crate::events::BuildChanged { build_id: id }.dispatch().into_future()).await?;
        }
    }
    Ok(())
}

/// How many pages a run compares between credit checks (a screenshot or text snapshot is one, a document one per page):
/// a build that runs out part-way overruns by at most this many pages, plus the document that crosses the line, and
/// the builds of the organization running at the same moment. Counting snapshots let a build of long documents
/// compare 200 of them, thousands of pages, between checks (#199).
pub const CREDIT_CHECK_EVERY: usize = 200;

/// Each of the build's documents' page counts, by snapshot id, from their renders.
async fn document_page_counts(build_id: i64) -> laravel::Result<HashMap<i64, usize>> {
    let rows = db::query!(
        "SELECT s.id, jsonb_array_length(r.pages)::BIGINT AS pages FROM snapshots s JOIN renders r ON r.id = s.render_id \
         WHERE s.build_id = {build_id} AND s.kind = 'document'"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| Ok((r.try_get::<i64>("id")?, usize::try_from(r.try_get::<i64>("pages")?).unwrap_or(0))))
        .collect()
}

/// Charge what the build has used so far and, when its organization is now out of credits, stop it as `run` does
/// (billing's listeners get their chance to reload first). `true` when it stopped. Outside any transaction.
async fn stop_part_way(build: &Build) -> laravel::Result<bool> {
    charge(build).await?;
    let project = Project::find_or_fail(build.project_id).await?;
    let org = Organization::find_or_fail(project.organization_id).await?;
    if !credits::out_of_credits_for(&org, Spender::for_build(&project, build)).await? {
        return Ok(false);
    }
    let build = stop_if_out_of_credits(Build::find_or_fail(build.id).await?).await?;
    if build.state != "failed" {
        return Ok(false);
    }
    drop_unneeded_renders(build.id).await?;
    Ok(true)
}

/// Fail a processing build whose stored `visualci.yml` no longer validates, rather than compare it with settings it
/// wasn't sent: its `error` names the field and the problem (shown by get_build, its page and its check's title), and
/// its queued renders that nothing else waits on are dropped.
///
/// # Errors
/// On a database error.
async fn fail_for_config(mut build: Build, invalid: &ConfigInvalid) -> laravel::Result<()> {
    tracing::warn!(build = build.id, reason = %invalid.reason, "stored visualci.yml no longer validates; failing the build");
    let error = Some(invalid.to_string());
    let completed_at = Some(laravel::now().timestamp());
    update!(build {
        state: "failed",
        conclusion: Some("failed".to_string()),
        review_state: "none",
        error_code: Some(CONFIG_INVALID.to_string()),
        error,
        completed_at,
    })
    .await?;
    drop_unneeded_renders(build.id).await
}

/// The error code on a build whose bundle upload was refused.
pub const BUNDLE_REFUSED: &str = "bundle_refused";

/// The build fails as a whole with an error code and its reason: a bundle upload was refused (`domain::bundles`, and
/// nothing it sent in that bundle was stored), or `gallery.strict` found untitled screenshots (`gallery_titles`).
async fn fail_with(mut build: Build, code: &str, error: String) -> laravel::Result<()> {
    let completed_at = Some(laravel::now().timestamp());
    update!(build {
        state: "failed",
        conclusion: Some("failed".to_string()),
        review_state: "none",
        error_code: Some(code.to_string()),
        error: Some(error),
        completed_at,
    })
    .await?;
    drop_unneeded_renders(build.id).await
}

/// The build concluded (or stopped): billing hears what was spent, and its checks, comment and pages follow.
async fn finished(build_id: i64, project_id: i64) -> laravel::Result<()> {
    // A merge commit's build waiting for this one goes on. Failing that (the sweep runs it again anyway) mustn't cost
    // this build its check, comment or billing.
    // Boxed, like the event below: a sync queue (tests) processes the woken builds inside this call.
    if let Err(e) = Box::pin(wake_merge_builds(build_id)).await {
        tracing::warn!(build_id, error = %e, "waking merge commit builds waiting on this one");
    }
    // And the other branches' builds waiting for this base branch build of a commit in their history
    if let Err(e) = Box::pin(wake_waiting_on_base(build_id)).await {
        tracing::warn!(build_id, error = %e, "waking builds waiting on this base branch build");
    }
    // The build's check and live pages first: billing's listeners (an automatic pack, the low-credit emails) call
    // Stripe and the outbox, and mustn't hold them up. Billing still hears when they fail (a forge that's down), and
    // the first error is returned.
    let changed = Box::pin(crate::events::BuildChanged { build_id }.dispatch().into_future()).await;
    let spent = match Project::find(project_id).await {
        Ok(Some(project)) => crate::events::CreditsSpent { organization_id: project.organization_id }.dispatch().await,
        Ok(None) => Ok(()),
        Err(e) => Err(e),
    };
    changed.and(spent)
}

/// A document's base, drawn the way the head is drawn.
enum Redraw {
    Ready(Box<Snapshot>),
    Waiting,
}

/// Documents compare with their base drawn the same way. When the head renders differently (its visualci.yml sets
/// another engine or DPI, or the renderer was upgraded), the base's PDF is drawn again with the head's settings. A base
/// that can't be drawn again (its file may be gone) compares with the render it has.
async fn redraw_base(
    settings: &BuildSettings<'_>,
    renderer_version: &str,
    head: &Snapshot,
    base: &Snapshot,
) -> laravel::Result<Redraw> {
    if head.kind != "document" || base.kind != "document" {
        return Ok(Redraw::Ready(Box::new(base.clone())));
    }
    let head_key = settings.renderer_key(&head.name, head.engine.as_deref(), renderer_version);
    redraw_as(settings, &head_key, head.build_id, base).await
}

/// [`redraw_base`] for a snapshot a build carries from a merged pull request's build: the base is drawn the way the
/// pull request's own render was (its renderer key), so the two compare the same document the same way.
async fn redraw_like(
    settings: &BuildSettings<'_>,
    made_by: i64,
    theirs: &Snapshot,
    base: &Snapshot,
) -> laravel::Result<Redraw> {
    if theirs.kind != "document" || base.kind != "document" {
        return Ok(Redraw::Ready(Box::new(base.clone())));
    }
    let key = match theirs.render_id {
        Some(id) => Render::find(id).await?.map(|r| r.renderer),
        None => None,
    };
    let Some(key) = key else { return Ok(Redraw::Ready(Box::new(base.clone()))) };
    redraw_as(settings, &key, made_by, base).await
}

/// A document base drawn with this renderer key: as it is when it already was, else its render with that key (queued
/// for `made_by` when there's none yet).
async fn redraw_as(settings: &BuildSettings<'_>, key: &str, made_by: i64, base: &Snapshot) -> laravel::Result<Redraw> {
    let base_key = match base.render_id {
        Some(id) => Render::find(id).await?.map(|r| r.renderer),
        None => None,
    };
    let Some(blob) = base.source_blob.clone() else { return Ok(Redraw::Ready(Box::new(base.clone()))) };
    if base_key.as_deref() == Some(key) {
        return Ok(Redraw::Ready(Box::new(base.clone())));
    }
    // Drawn again only because VisualCI's renderer was upgraded (the same engine and DPI): free for the build. A change
    // to the project's own settings (engine, DPI) is charged like any page it draws.
    let renderer_update = base_key.as_deref().is_some_and(|b| super::projects::only_version_differs(b, key));
    let render = super::renders::find_or_queue_as(
        settings.project.id,
        &base.source_fingerprint,
        key,
        &blob,
        Some(made_by),
        renderer_update,
    )
    .await?;
    Ok(match render.state.as_str() {
        "done" => {
            let mut redrawn = base.clone();
            redrawn.render_id = Some(render.id);
            Redraw::Ready(Box::new(redrawn))
        }
        "failed" => Redraw::Ready(Box::new(base.clone())),
        _ => Redraw::Waiting,
    })
}

type Key = (String, String);

/// The build whose settings count as approved for builds anchored on `build`: the build itself, unless its
/// "visualci.yml" item wasn't approved, in which case the build that item was compared with (and so on).
async fn approved_settings_build(mut build: Build) -> laravel::Result<Build> {
    for _ in 0..20 {
        let item = Snapshot::query()
            .filter(Snapshot::build_id.eq(build.id) & Snapshot::platform.eq(CONFIG_PLATFORM))
            .first()
            .await?;
        let approved = matches!(build.review_state.as_str(), "approved" | "auto_approved");
        let Some(item) = item.filter(|i| !approved && i.review.as_deref() != Some("approved")) else {
            return Ok(build);
        };
        let Some(base_id) = item.meta.get("base_build_id").and_then(serde_json::Value::as_i64) else {
            return Ok(build);
        };
        build = Build::find_or_fail(base_id).await?;
    }
    Ok(build)
}

/// Queue (or find) a document's render. A PDF sent without a fingerprint (sc-8999) takes its blob's, from an earlier
/// render of the file; a file never drawn before is drawn under its own hash (the same bytes always draw the same), and
/// the renderer reports its fingerprint ([`super::renders::complete`]).
///
/// # Errors
/// On a database error.
async fn queue_render(project_id: i64, renderer: &str, snapshot: &mut Snapshot) -> laravel::Result<Render> {
    let blob = snapshot.source_blob.clone().unwrap_or_default();
    if snapshot.source_fingerprint.is_empty()
        && let Some(source_fingerprint) = crate::models::Blob::find(blob.clone()).await?.and_then(|b| b.pdf_fingerprint)
    {
        update!(snapshot { source_fingerprint }).await?;
    }
    let key = if snapshot.source_fingerprint.is_empty() { blob.clone() } else { snapshot.source_fingerprint.clone() };
    let renderer_update = drawn_by_an_older_renderer(project_id, &key, renderer).await?;
    super::renders::find_or_queue_as(project_id, &key, renderer, &blob, Some(snapshot.build_id), renderer_update).await
}

/// Whether the project already has this PDF drawn under the same engine and DPI by another renderer version: drawing
/// it again under `renderer` is then only a renderer update, which isn't charged. A new or changed PDF has no such
/// render (its fingerprint differs), so it's charged as always.
///
/// # Errors
/// On a database error.
async fn drawn_by_an_older_renderer(project_id: i64, fingerprint: &str, renderer: &str) -> laravel::Result<bool> {
    // Only the keys: a render's row carries its pages' text.
    let drawn = db::query!(
        "SELECT renderer FROM renders WHERE project_id = {project_id} AND source_fingerprint = {fingerprint} \
           AND state = 'done' AND renderer <> {renderer}"
    )
    .select()
    .await?;
    Ok(drawn.iter().any(|row| {
        row.try_get::<String>("renderer").is_ok_and(|key| super::projects::only_version_differs(&key, renderer))
    }))
}

/// Once a document's render is done: a PDF sent without a fingerprint takes the one the renderer reported for its
/// file, or the file's hash when it reported none (an older renderer), as the CLI fingerprints a PDF it can't parse.
///
/// # Errors
/// On a database error.
async fn fill_document_fingerprint(snapshot: &mut Snapshot) -> laravel::Result<()> {
    if !snapshot.source_fingerprint.is_empty() {
        return Ok(());
    }
    let blob = snapshot.source_blob.clone().unwrap_or_default();
    let reported = crate::models::Blob::find(blob.clone()).await?.and_then(|b| b.pdf_fingerprint);
    let source_fingerprint = reported.unwrap_or(blob);
    update!(snapshot { source_fingerprint }).await
}

/// Process a finalized build as far as it can go: confirm uploads, queue renders, and once every render is done,
/// compare and conclude. Returns whether the build concluded (false while renders are outstanding). The caller holds
/// [`exclusive`]; this runs outside any transaction, so storage requests, decoding and diffing never hold a database
/// connection or a row lock (blob rows above all, which uploads register). Per-snapshot results commit as they go and
/// are safe to write again (a run killed part-way is run again); the conclusion is one short transaction at the end.
///
/// Its steps are async fns of their own, each boxed where it's called: keep them apart. A debug build gives every
/// temporary of an async fn its own stack slot, so this was one ~270 KB stack frame when it was one function, and a sync
/// queue (tests) nests runs (a merge commit's build is processed inside its pull request's, via `finished`), which
/// overflowed the test threads' 2 MB stacks. Split, only the running step's frame is on the stack.
///
/// # Errors
/// On a database or storage error.
pub async fn process(build: Build, store: &BlobStore, renderer_version: &str) -> laravel::Result<bool> {
    if build.state != "processing" {
        return Ok(build.state == "completed");
    }
    let project = Project::find_or_fail(build.project_id).await?;
    let settings = match BuildSettings::new(&project, &build) {
        Ok(s) => s,
        Err(invalid) => {
            boxed(|| fail_for_config(build, &invalid)).await?;
            return Ok(true);
        }
    };
    let cx = &Steps { build: &build, settings: &settings, store, renderer_version };
    if let Some(done) = boxed(|| prepare(cx)).await? {
        return Ok(done);
    }
    let Some(Confirmed { snapshots, started, fingerprints_ms }) = boxed(|| confirm(cx)).await? else {
        return Ok(false);
    };
    if let Some(error) = super::gallery_titles::error(&project, &build, &snapshots) {
        boxed(|| fail_with(build.clone(), super::gallery_titles::GALLERY_UNTITLED, error)).await?;
        return Ok(true);
    }
    let Some(mut bases) = boxed(|| find_bases(cx, &snapshots)).await? else {
        return Ok(false);
    };
    let compare_started = std::time::Instant::now();
    let Some(seen) = boxed(|| compare_all(cx, snapshots, &bases)).await? else {
        // Stopped part-way: out of credits.
        return Ok(true);
    };
    let compare_ms = compare_started.elapsed().as_millis();
    let finish_started = std::time::Instant::now();
    let unreviewed = boxed(|| fill_in(cx, &seen, &bases)).await?;
    let warnings = boxed(|| warnings_of(cx, &mut bases, unreviewed.as_ref())).await?;
    let base_build_id = bases.anchor.as_ref().map(|a| a.id);
    let has_base = !bases.base_snapshots.is_empty();
    // It carried a change from the branch's previous build, which never finished, or that build isn't in its history:
    // it waits for a review.
    let hold = unreviewed.as_ref().is_some_and(|u| u.unfinished.is_some() || u.held.is_some()) || bases.merge.hold;
    let concluded = boxed(|| settle(build.id, &project.default_branch, base_build_id, has_base, hold, warnings)).await;
    super::unstable::mark_reruns(&build, store).await;
    // Where a slow run's time went: uploads and fingerprints, comparing, and the rest up to the conclusion.
    tracing::info!(
        build = build.id,
        snapshots = seen.len(),
        fingerprints_ms,
        compare_ms,
        finish_ms = finish_started.elapsed().as_millis(),
        total_ms = started.elapsed().as_millis(),
        "processed a build"
    );
    concluded
}

/// What every step of [`process`] works on.
struct Steps<'a> {
    build: &'a Build,
    settings: &'a BuildSettings<'a>,
    store: &'a BlobStore,
    renderer_version: &'a str,
}

/// [`process`]'s first step: `Some` when the build is done with for now (whether it concluded), before any snapshot is
/// looked at.
async fn prepare(cx: &Steps<'_>) -> laravel::Result<Option<bool>> {
    let (build, id) = (cx.build, cx.build.id);
    // Its bundle uploads (sc-8868): wait while one is being unpacked (the unpacking runs the build again), and fail
    // with the reason when one was refused.
    match super::bundles::readiness(id).await? {
        super::bundles::Readiness::Ready => {}
        super::bundles::Readiness::Waiting => return Ok(Some(false)),
        super::bundles::Readiness::Refused(error) => {
            fail_with(build.clone(), BUNDLE_REFUSED, error).await?;
            return Ok(Some(true));
        }
    }
    // The "visualci.yml" item is worked out again below.
    db::query!("DELETE FROM snapshots WHERE build_id = {id} AND platform = 'visualci'").delete().await?;
    // A CI build sent nothing, on a commit an earlier build of its suite compared (a rerun of only the failed jobs):
    // it shows that build's result rather than failing as empty.
    if let Some(done) = Box::pin(super::reruns::follow(build)).await? {
        return Ok(Some(done));
    }
    // A subset build waits for the branch's previous build of its suite to conclude: its rows say which snapshots this
    // build didn't send still carry an unreviewed change (sc-9763).
    if super::reruns::waits_for_previous(build).await? {
        return Ok(Some(false));
    }
    Ok(None)
}

/// The build's snapshots with their uploads confirmed and their renders done ([`confirm`]).
struct Confirmed {
    snapshots: Vec<Snapshot>,
    started: std::time::Instant,
    fingerprints_ms: u128,
}

/// Confirm the uploads the build needs and queue its renders: `None` while a render is outstanding.
async fn confirm(cx: &Steps<'_>) -> laravel::Result<Option<Confirmed>> {
    let id = cx.build.id;
    let mut snapshots: Vec<Snapshot> = Snapshot::query()
        .filter(Snapshot::build_id.eq(id))
        .order_by(Snapshot::name.asc())
        .order_by(Snapshot::platform.asc())
        .get()
        .await?;

    // Confirm the uploads the build needs: sources of snapshots that have no render.
    let needed: Vec<String> = snapshots
        .iter()
        .filter(|s| s.render_id.is_none() && s.state != "removed")
        .filter_map(|s| s.source_blob.clone())
        .collect();
    let started = std::time::Instant::now();
    let missing = super::blobs::confirm_uploads(cx.store, &needed).await?;
    let concurrency = laravel::config().section::<crate::config::Processing>().fingerprint_concurrency;
    super::compare_images::fill_image_fingerprints(&mut snapshots, &missing, cx.store, concurrency).await?;
    let mut fingerprints_ms = started.elapsed().as_millis();

    let mut waiting = false;
    for snapshot in &mut snapshots {
        if snapshot.state == "failed" || snapshot.state == "removed" {
            continue;
        }
        let blob_missing = snapshot.source_blob.as_ref().is_some_and(|b| missing.contains(b));
        if snapshot.kind == "document" {
            if snapshot.render_id.is_none() {
                if blob_missing {
                    mark_failed(snapshot, "the PDF was never uploaded").await?;
                    continue;
                }
                let key = cx.settings.renderer_key(&snapshot.name, snapshot.engine.as_deref(), cx.renderer_version);
                let render = queue_render(cx.settings.project.id, &key, snapshot).await?;
                let render_id = Some(render.id);
                update!(snapshot { render_id }).await?;
            }
            let render = Render::find_or_fail(snapshot.render_id.unwrap_or_default()).await?;
            match render.state.as_str() {
                "done" => fill_document_fingerprint(snapshot).await?,
                "failed" => {
                    let error = super::renders::failure_shown(&render);
                    mark_failed(snapshot, &error).await?;
                }
                _ => waiting = true,
            }
        } else if blob_missing {
            mark_failed(snapshot, "the file was never uploaded").await?;
        }
    }
    if !waiting {
        // Only on the run that compares, not each wait for a render (a file that won't decode would be read each time).
        let reading = std::time::Instant::now();
        super::blobs::fill_infos(&snapshots, &missing, cx.store, concurrency).await?;
        fingerprints_ms += reading.elapsed().as_millis();
    }
    Ok((!waiting).then_some(Confirmed { snapshots, started, fingerprints_ms }))
}

/// What the build is compared with ([`find_bases`]).
struct Bases {
    /// The anchor build ("compared with #N").
    anchor: Option<Build>,
    /// Each snapshot's baseline row.
    baseline_rows: HashMap<Key, i64>,
    /// Each snapshot's base as resolved, before it was drawn again.
    originals: HashMap<Key, Snapshot>,
    /// Each snapshot's base, drawn the way the head is.
    base_snapshots: HashMap<Key, Snapshot>,
    carry: groups::Carry,
    merge: FromMerges,
}

/// Each snapshot's own baseline, the anchor build, and what the pull requests merged at this commit bring: `None` while
/// a base is being drawn again, or a merged pull request's build is still running.
async fn find_bases(cx: &Steps<'_>, snapshots: &[Snapshot]) -> laravel::Result<Option<Bases>> {
    let (build, settings, id) = (cx.build, cx.settings, cx.build.id);
    let (resolved, anchor) = boxed(|| baselines::resolve(build, settings.project)).await?;
    if Box::pin(wait_for_base(build, settings.project, anchor.as_ref())).await? {
        return Ok(None);
    }
    let baseline_rows: HashMap<(String, String), i64> =
        resolved.iter().filter_map(|(k, r)| r.row.as_ref().map(|row| (k.clone(), row.id))).collect();
    let originals: HashMap<(String, String), Snapshot> =
        resolved.iter().map(|(k, Resolved { snapshot, .. })| (k.clone(), snapshot.clone())).collect();
    let mut base_snapshots: HashMap<(String, String), Snapshot> =
        resolved.into_iter().map(|(key, r)| (key, r.snapshot)).collect();

    let mut waiting = false;
    for snapshot in snapshots.iter().filter(|s| s.state != "failed") {
        let key = (snapshot.name.clone(), snapshot.platform.clone());
        if let Some(base) = base_snapshots.get(&key) {
            match redraw_base(settings, cx.renderer_version, snapshot, base).await? {
                Redraw::Ready(b) => {
                    base_snapshots.insert(key, *b);
                }
                Redraw::Waiting => waiting = true,
            }
        }
    }
    // What the build didn't send: a subset build (CI skipped the jobs whose inputs didn't change) and the groups that
    // matched their baselines carry it forward unchanged, save what a pull request merged at this commit changed
    // without a review ([`from_merges`]); anything else was removed.
    let carry = groups::carry(build).await?;
    let sent: HashSet<Key> = snapshots.iter().map(|s| (s.name.clone(), s.platform.clone())).collect();
    let mut merge = boxed(|| from_merges(build, &carry, &sent, &base_snapshots)).await?;
    if merge.waiting {
        return Ok(None);
    }
    for (key, theirs) in &merge.carried {
        if let Some(base) = base_snapshots.get(key) {
            match redraw_like(settings, id, theirs, base).await? {
                Redraw::Ready(b) => {
                    merge.bases.insert(key.clone(), *b);
                }
                Redraw::Waiting => waiting = true,
            }
        }
    }
    Ok((!waiting).then_some(Bases { anchor, baseline_rows, originals, base_snapshots, carry, merge }))
}

/// Compare each snapshot the build sent with its base. Returns the keys it saw, or `None` when the organization ran
/// out of credits part-way and the build stopped.
async fn compare_all(cx: &Steps<'_>, snapshots: Vec<Snapshot>, bases: &Bases) -> laravel::Result<Option<HashSet<Key>>> {
    let (id, base_snapshots) = (cx.build.id, &bases.base_snapshots);
    let mut seen = HashSet::new();
    let page_counts = document_page_counts(id).await?;
    let (mut compared, mut next_check) = (0usize, CREDIT_CHECK_EVERY);
    let mut same_file = super::compare_images::SameFile::default();
    let mut running = super::compare_images::Running::new(&snapshots, base_snapshots).await?;
    let (store, settings, branch) = (cx.store, cx.settings, cx.build.branch.as_str());
    for mut snapshot in snapshots {
        seen.insert((snapshot.name.clone(), snapshot.platform.clone()));
        if snapshot.state == "failed" {
            // A failure stands for the version it was compared with (baselines: approving it keeps that baseline), and
            // its page shows that version beside the error: a test that crashed (sc-9177) or a file that never came.
            let key = (snapshot.name.clone(), snapshot.platform.clone());
            if let Some(base) = base_snapshots.get(&key)
                && snapshot.base_snapshot_id != Some(base.id)
            {
                let base_snapshot_id = Some(base.id);
                update!(snapshot { base_snapshot_id }).await?;
            }
            continue;
        }
        // Out of credits part-way through a large build: stop between batches rather than compare the rest
        // (sc-9146). Document builds already stop between render waits, in `run`.
        // A deploy is replacing this worker: stop here, and `run` queues the build again for another worker, which
        // processes it from the start (comparing a snapshot again replaces its pages).
        if super::shutdown::stopping() {
            running.finish().await?;
            return Err(super::shutdown::Stopped.into());
        }
        compared += page_counts.get(&snapshot.id).copied().unwrap_or(1).max(1);
        if compared >= next_check {
            next_check = compared + CREDIT_CHECK_EVERY;
            running.finish().await?;
            if boxed(|| stop_part_way(cx.build)).await? {
                same_file.write().await?;
                return Ok(None);
            }
        }
        let key = (snapshot.name.clone(), snapshot.platform.clone());
        let (base, baseline) = (base_snapshots.get(&key), bases.baseline_rows.get(&key).copied());
        if same_file.take(&snapshot, base, baseline) {
            continue;
        }
        // Several at once (`compare_images::Running`): each writes its own snapshot's results.
        let cost = running.cost(&snapshot, base);
        let work = Box::pin(async move {
            // A screenshot unchanged from a version its branch drifted to is measured from the last one reviewed
            match boxed(|| super::drift::compare(&mut snapshot, store, settings, (base, baseline), branch)).await {
                Ok(row) => super::drift::set_baseline_id(&mut snapshot, row).await,
                Err(e) if super::outage::out_of_reach(&e) => Err(e), // the run stops; the build is tried again
                Err(e) => {
                    tracing::warn!(build = id, snapshot = snapshot.id, error = %e, "comparing a snapshot failed");
                    mark_failed(&mut snapshot, &super::compare::failure_message(&e)).await
                }
            }
        });
        running.start(cost, work).await?;
    }
    running.finish().await?;
    same_file.write().await?;
    Ok(Some(seen))
}

/// After comparing: carry forward or source what the build didn't send, and record what it removed. Returns what it
/// carried from the branch's previous build without a review (sc-9763), for the warnings and the conclusion.
#[allow(clippy::too_many_lines)]
async fn fill_in(
    cx: &Steps<'_>,
    seen: &HashSet<Key>,
    bases: &Bases,
) -> laravel::Result<Option<super::reruns::UnreviewedCarry>> {
    let (build, settings, store, id) = (cx.build, cx.settings, cx.store, cx.build.id);
    let grouping = groups::grouping(build.group_depth);
    let Bases { baseline_rows, originals, base_snapshots, carry, merge, .. } = bases;
    let sent_keys: HashSet<String> = seen.iter().map(|(name, _)| grouping.key(name)).collect();
    let mut carried: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut removed: Vec<(String, String)> = Vec::new();
    for key in base_snapshots.keys() {
        if seen.contains(key) {
            continue;
        }
        if merge.removed.contains(key) {
            removed.push(key.clone());
        } else if build.subset || carry.covers(&key.0) {
            carried.entry(grouping.key(&key.0)).or_default().push(key.clone());
        } else {
            removed.push(key.clone());
        }
    }
    // A subset build's skipped snapshots that the branch's previous build changed or added without an approval carry
    // that version, compared with the baseline, rather than the baseline itself: it still needs a review (sc-9763).
    let mut unreviewed = super::reruns::unreviewed_carry(build, seen, carry).await?;
    // At a merge commit, what a merged pull request's build covered stands as the pull request's head left it (even
    // when that's the baseline its approval made), not as the branch's older unreviewed version, nor its rejection.
    if let Some(u) = unreviewed.as_mut() {
        u.rows.retain(|key, _| !merge.touched.contains(key));
    }
    let from_branch = unreviewed.as_ref().map(|u| &u.rows);
    for (key, row) in from_branch.into_iter().flatten() {
        if row.state == "removed" {
            // Removed there without an approval: removed here too, not carried.
            for keys in carried.values_mut() {
                keys.retain(|k| k != key);
            }
            if base_snapshots.contains_key(key) && !removed.contains(key) {
                removed.push(key.clone());
            }
        } else if !base_snapshots.contains_key(key) {
            carried.entry(grouping.key(&key.0)).or_default().push(key.clone());
        }
    }
    carried.retain(|_, keys| !keys.is_empty());
    let branch_groups: HashSet<String> =
        from_branch.into_iter().flat_map(HashMap::keys).map(|k| grouping.key(&k.0)).collect();
    // What a merged pull request carries (#279) comes before the branch's unreviewed version: it's the pull request's
    // head, newer than anything the branch had. What it added has no baseline here.
    for key in merge.carried.keys() {
        if seen.contains(key) {
            continue;
        }
        removed.retain(|k| k != key);
        if !carried.values().any(|keys| keys.contains(key)) {
            carried.entry(grouping.key(&key.0)).or_default().push(key.clone());
        }
    }
    let merged_groups: HashSet<String> =
        merge.carried.keys().chain(merge.removed.iter()).map(|k| grouping.key(&k.0)).collect();
    // A carried group the build sent nothing of, whose baselines one earlier build holds exactly, is read from that
    // build: no rows are written for it (docs/design-storage.md).
    let mut candidates = BTreeMap::new();
    for (group, keys) in &carried {
        if sent_keys.contains(group)
            || build.mode != "ci"
            || branch_groups.contains(group)
            || merged_groups.contains(group)
        {
            continue;
        }
        let bases: Vec<&Snapshot> = keys.iter().filter_map(|k| base_snapshots.get(k)).collect();
        let unchanged_render =
            keys.iter().all(|k| base_snapshots.get(k).map(|b| b.render_id) == originals.get(k).map(|o| o.render_id));
        if bases.len() != keys.len() || !unchanged_render {
            continue;
        }
        let entries: Vec<Entry> = bases.iter().map(|s| groups::entry_of(s)).collect();
        let Some(g) = manifest::groups(&entries, grouping).into_iter().next() else { continue };
        candidates.insert(group.clone(), Candidate { base_ids: bases.iter().map(|b| b.id).collect(), hash: g.hash });
    }
    let sourced = groups::holders(build.project_id, &candidates).await?;
    // A group a subset build carries only because CI skipped its jobs holds the baseline, not anything this run made.
    let skipped: HashSet<String> = carried
        .iter()
        .filter(|(_, keys)| build.subset && keys.iter().all(|k| !carry.covers(&k.0)))
        .map(|(group, _)| group.clone())
        .collect();
    groups::record_sources(id, &candidates, &sourced, &skipped).await?;
    for (group, keys) in &carried {
        if sourced.contains_key(group) {
            continue;
        }
        for key in keys {
            let base = base_snapshots.get(key);
            let theirs = from_branch.and_then(|rows| rows.get(key)).filter(|s| s.state != "removed");
            let Some(source) = merge.carried.get(key).or(theirs).or(base) else { continue };
            let compared_with = merge.bases.get(key).or(base);
            boxed(|| carry_forward(build, settings, store, source, compared_with)).await?;
        }
    }
    boxed(|| approve_merged(build, merge)).await?;
    for (name, platform) in &removed {
        let Some(base) = base_snapshots.get(&(name.clone(), platform.clone())) else { continue };
        let pid = laravel::str::uuid7();
        let (kind, fingerprint, blob, render_id, environment) =
            (&base.kind, &base.source_fingerprint, &base.source_blob, base.render_id, &base.environment);
        let group_key = grouping.key(name);
        let (base_id, baseline_id) = (base.id, baseline_rows.get(&(name.clone(), platform.clone())).copied());
        db::query!(
            "INSERT INTO snapshots (pid, build_id, group_key, name, platform, kind, source_fingerprint, source_blob, \
               render_id, environment, state, base_snapshot_id, baseline_id) \
             VALUES ({pid}, {id}, {group_key}, {name}, {platform}, {kind}, {fingerprint}, {blob}, {render_id}, \
               {environment}, 'removed', {base_id}, {baseline_id}) \
             ON CONFLICT (build_id, name, platform) DO NOTHING"
        )
        .insert()
        .await?;
    }

    // A change the branch's previous build had rejected stays rejected, carried or removed.
    if let Some(unreviewed) = &unreviewed {
        super::reruns::keep_rejections(id, unreviewed).await?;
    }
    Ok(unreviewed)
}

/// The build's warnings, for its conclusion.
async fn warnings_of(
    cx: &Steps<'_>,
    bases: &mut Bases,
    unreviewed: Option<&super::reruns::UnreviewedCarry>,
) -> laravel::Result<serde_json::Value> {
    let (build, settings, store, id) = (cx.build, cx.settings, cx.store, cx.build.id);
    let project = settings.project;
    let Bases { anchor, merge, .. } = bases;
    // The file's settings: a loosening ci_mode it can't use, ignore rules that matched nothing, and whether they hide
    // more than the base build's (then the build gets a "visualci.yml" item to review).
    let mut warnings = settings.config_warnings();
    if let Some(u) = unreviewed.filter(|u| !u.rows.is_empty()) {
        warnings.push(u.warning());
    }
    if let Some(number) = unreviewed.and_then(|u| u.unfinished) {
        warnings.push(super::reruns::unfinished_previous_warning(number));
    }
    if let Some(held) = unreviewed.and_then(|u| u.held.as_ref()) {
        warnings.push(held.warning());
    }
    let rows = super::snapshots::of_build(id).await?;
    warnings.extend(super::gallery_titles::warning(project, build, &rows));
    warnings.extend(super::runner_os::warning(build, anchor.as_ref(), &rows));
    // What the merged pull requests brought that comes out as a change here, by the build it came from.
    for pr_build in &merge.builds {
        let n = rows
            .iter()
            .filter(|s| is_change(s) && merge.from.get(&(s.name.clone(), s.platform.clone())) == Some(&pr_build.id))
            .count();
        if n > 0 {
            // One line: the build page explains it in a (?)
            warnings.push(format!(
                "{n} {} from build #{} of {}, merged at this commit.",
                if n == 1 { "change" } else { "changes" },
                pr_build.number,
                pr_build.branch,
            ));
        }
    }
    warnings.append(&mut merge.warnings);
    let names: Vec<String> = rows.into_iter().map(|s| s.name).collect();
    warnings.extend(settings.unmatched_rule_warnings(&names, build).await?);
    // Compare the settings with the anchor's approved ones: when the anchor's own visualci.yml item wasn't approved,
    // with the settings that item was compared with.
    if let Some(a) = anchor.as_ref() {
        let base = approved_settings_build(a.clone()).await?;
        // A base whose own file no longer validates can't say what it hid: compare with the project's settings, and
        // say so in the build's warnings.
        let base_settings = BuildSettings::new(project, &base).unwrap_or_else(|invalid| {
            warnings.push(format!(
                "Build #{}'s visualci.yml no longer validates ({}): compared with the project's settings.",
                base.number, invalid.reason
            ));
            BuildSettings::of_project(project)
        });
        if settings.hides_more_than(&base_settings) {
            let base_item = Snapshot::query()
                .filter(Snapshot::build_id.eq(base.id) & Snapshot::platform.eq(CONFIG_PLATFORM))
                .first()
                .await?;
            record_config_change(
                id,
                base.id,
                base_item.map(|s| s.id),
                &base_settings.review_settings(),
                &settings.review_settings(),
            )
            .await?;
        }
    }

    // Changes made only of changes merged pull requests approved say so (a hint). A failure here costs the hint, never
    // the build.
    if let Err(e) = super::matching::mark(store, build).await {
        tracing::warn!(build = id, error = %e, "matching approved changes");
    }
    // The same change on several snapshots is shown and reviewed once (`change_groups`). A failure costs the groups.
    if let Err(e) = super::change_groups::mark(store, id).await {
        tracing::warn!(build = id, error = %e, "working out change keys");
    }
    // A merge queue build's changes made only of its pull requests' approved changes settle (`composition`)
    if let Err(e) = super::composition::mark(store, build).await {
        tracing::warn!(build = id, error = %e, "settling by composition");
    }
    // Derived snapshots changed only where they draw their sources (`derived`): an uploader's own word dropped first,
    // whatever happens next
    super::derived::clear(build).await?;
    if let Err(e) = super::derived::mark(store, build, anchor.is_some()).await {
        tracing::warn!(build = id, error = %e, "checking derived snapshots");
    }

    // A local run the expiry finished keeps saying so.
    let earlier: Vec<String> = serde_json::from_value(build.warnings.clone()).unwrap_or_default();
    if earlier.iter().any(|w| w == LOCAL_FINISHED) {
        warnings.push(LOCAL_FINISHED.to_string());
    }
    // So does a build an empty rerun finalized, or a rerun reopened.
    let kept =
        |w: &&String| w.starts_with(super::reruns::ADOPTED_PREFIX) || w.starts_with(super::reruns::REOPENED_PREFIX);
    warnings.extend(earlier.iter().filter(kept).cloned());
    Ok(serde_json::json!(warnings))
}

/// The conclusion, in one short transaction of database work only, under the build's advisory lock (a review takes it
/// too): still processing (another run may have concluded it), it's charged, its unchanged groups are read from the
/// builds that hold them, and it's concluded, all or nothing. Returns whether it concluded.
async fn settle(
    id: i64,
    default_branch: &str,
    base_build_id: Option<i64>,
    has_base: bool,
    hold: bool,
    warnings: serde_json::Value,
) -> laravel::Result<bool> {
    // A deadlock or serialization failure runs it again at once, rather than after ProcessBuild's backoff (sc-11754)
    Box::pin(db::transaction_with_attempts(3, async |_| {
        lock(id).await?;
        let mut build = Build::find_or_fail(id).await?;
        if build.state != "processing" {
            return Ok(build.state == "completed");
        }
        // What depends on the build's own rows comes before sourcing deletes the unchanged ones: the charge, and
        // whether it sent anything (an empty build fails). The build's advisory lock is held already.
        boxed(|| charge_locked(&build)).await?;
        let sent: i64 = db::query!(
            "SELECT COUNT(*) FROM snapshots WHERE build_id = {id} AND NOT carried_forward AND state <> 'removed' \
               AND platform <> 'visualci'"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        boxed(|| groups::source_unchanged(&build)).await?;
        // Changes this branch already approved in an earlier build, content for content (after a rebase).
        boxed(|| super::carried_approvals::apply(&build, base_build_id)).await?;
        // Then changes main approved since the branch left it, as main's (wired here for the #675 review)
        boxed(|| super::on_main::settle(&build)).await?;
        // Then a pull request's changes made only of a merged pull request's approved change, as that one's
        boxed(|| super::matched::settle(&build)).await?;
        // Then a merge queue build's changes made of its pull requests' approved parts
        boxed(|| super::composition::apply(&build)).await?;
        // Then pictures of approved snapshots (`derived`)
        boxed(|| super::derived::apply(&build)).await?;
        let warnings = warnings.clone();
        update!(build { warnings }).await?;
        let build = boxed(|| conclude(build, default_branch, base_build_id, has_base, sent, hold)).await?;
        if build.review_state == "auto_approved" {
            // Nothing to review (or the default branch's first build): its changes are the baselines now.
            let all = super::snapshots::of_build(build.id).await?;
            let changes: Vec<&Snapshot> = all.iter().filter(|s| !is_config_item(s)).collect();
            boxed(|| baselines::record(&build, &changes, None, None, "auto")).await?;
        }
        Ok(true)
    }))
    .await
}

/// Carry a snapshot the build didn't send into it as its own row, compared with its base: the base itself (unchanged),
/// the branch's previous build's unapproved version, or at a merge commit the pull request's (changed, or added). An
/// outage (`outage::out_of_reach`) leaves it pending, for the run that retries the build.
async fn carry_forward(
    build: &Build,
    settings: &BuildSettings<'_>,
    store: &BlobStore,
    source: &Snapshot,
    base: Option<&Snapshot>,
) -> laravel::Result<()> {
    let (id, pid) = (build.id, laravel::str::uuid7());
    let group_key = groups::grouping(build.group_depth).key(&source.name);
    let (name, platform, kind, format, fingerprint, blob, render_id, engine, rules, environment, threshold, aa, meta) = (
        &source.name,
        &source.platform,
        &source.kind,
        &source.format,
        &source.source_fingerprint,
        &source.source_blob,
        source.render_id,
        &source.engine,
        &source.ignore_rules,
        &source.environment,
        source.threshold,
        source.ignore_anti_aliasing,
        &source.meta,
    );
    // A retried run finds the row there already, and compares it again only if the run before stopped first.
    let inserted = db::query!(
        "INSERT INTO snapshots (pid, build_id, group_key, name, platform, kind, format, source_fingerprint, source_blob, \
           render_id, engine, ignore_rules, environment, threshold, ignore_anti_aliasing, meta, state, carried_forward) \
         VALUES ({pid}, {id}, {group_key}, {name}, {platform}, {kind}, {format}, {fingerprint}, {blob}, {render_id}, \
           {engine}, {rules}, {environment}, {threshold}, {aa}, {meta}, 'pending', true) \
         ON CONFLICT (build_id, name, platform) DO NOTHING"
    )
    .insert()
    .await?
    .rows_affected();
    let mut carried = Snapshot::query()
        .filter(Snapshot::build_id.eq(id) & Snapshot::name.eq(name.as_str()) & Snapshot::platform.eq(platform.as_str()))
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("the carried snapshot wasn't saved"))?;
    if inserted == 0 && !(carried.carried_forward && carried.state == "pending") {
        return Ok(());
    }
    match boxed(|| compare(&mut carried, store, settings, base)).await {
        Err(e) if !super::outage::out_of_reach(&e) => {
            tracing::warn!(build = id, snapshot = carried.id, error = %e, "carrying a snapshot forward failed");
            mark_failed(&mut carried, &super::compare::failure_message(&e)).await
        }
        other => other,
    }
}

/// Count snapshot states (a config item counts apart).
#[must_use]
pub fn stats_of(snapshots: &[Snapshot]) -> Stats {
    let mut stats = Stats::default();
    for s in snapshots {
        if is_config_item(s) {
            stats.config += usize::from(is_change(s));
            continue;
        }
        stats.total += 1;
        match s.state.as_str() {
            "unchanged" => stats.unchanged += 1,
            "changed" => stats.changed += 1,
            "added" => stats.added += 1,
            "removed" => stats.removed += 1,
            "ignored" => stats.ignored += 1,
            "failed" => stats.failed += 1,
            _ => stats.pending += 1,
        }
    }
    stats
}

/// Count snapshot states, set the conclusion and review state, and mark the build completed. `sent` is how many
/// snapshots the build was sent itself: none means the upload found nothing, which mustn't pass as "unchanged".
/// `hold`: the build can't be known to be clean (the branch's previous build was still processing,
/// `reruns::unfinished_previous_warning`, or it took a merged pull request's versions without waiting for all of them,
/// `FromMerges::hold`), so it concludes with changes and waits for a review rather than passing or being approved on
/// its own.
async fn conclude(
    mut build: Build,
    default_branch: &str,
    base_build_id: Option<i64>,
    has_base: bool,
    sent: i64,
    hold: bool,
) -> laravel::Result<Build> {
    let all = super::snapshots::of_build(build.id).await?;
    let stats = stats_of(&all);
    let empty = sent == 0 && !build.allow_empty;
    let conclusion = if stats.failed > 0 || empty {
        "failed"
    } else if stats.changes() > 0 || hold {
        "changes"
    } else {
        "unchanged"
    };
    let nothing_to_compare = first_build::approved_as_sent(&build, default_branch, has_base).await?;
    // A carried (or removed) change the branch's previous build had rejected keeps its rejection
    // (`reruns::keep_rejections`): carried approvals are the only other review a build being concluded has.
    let rejected = all.iter().any(|s| is_change(s) && s.review.as_deref() == Some("rejected"));
    // Every change already approved: a merged pull request's version it approved (`approve_merged`), or an earlier
    // approval on the branch carried (`carried_approvals`). Approved as it stands.
    let approved = all.iter().filter(|s| is_change(s)).all(|s| s.review.as_deref() == Some("approved"));
    let review_state = match conclusion {
        "failed" => "none",
        _ if rejected => "rejected",
        // A fork pull request's images come from code nobody reviewed: a person approves them, unchanged or not
        _ if hold || build.from_fork => "pending",
        "unchanged" => "auto_approved",
        "changes" if approved => "approved",
        _ if nothing_to_compare => "auto_approved",
        _ => "pending",
    };
    let stats = serde_json::to_value(&stats).unwrap_or_default();
    let error = empty.then(|| EMPTY_BUILD.to_string());
    let (conclusion, review_state) = (Some(conclusion.to_string()), review_state.to_string());
    let completed_at = Some(laravel::now().timestamp());
    update!(build { state: "completed", conclusion, review_state, base_build_id, stats, completed_at, error }).await?;
    Ok(build)
}

/// Recount after a review action changed snapshot states (an ignored change, an accepted variant).
///
/// # Errors
/// On a database error.
pub async fn recount(mut build: Build) -> laravel::Result<Build> {
    let all = super::snapshots::of_build(build.id).await?;
    let stats = stats_of(&all);
    let changes = stats.changes();
    let stats = serde_json::to_value(&stats).unwrap_or_default();
    if build.conclusion.as_deref() == Some("changes") && changes == 0 {
        let review_state = if build.review_state == "pending" && !build.from_fork {
            "auto_approved".into()
        } else {
            build.review_state.clone()
        };
        update!(build { stats, conclusion: Some("unchanged".to_string()), review_state }).await?;
    } else {
        update!(build { stats }).await?;
    }
    Ok(build)
}

/// A build stopped: its queued renders that no other receiving or processing build waits on aren't drawn, and the
/// ones another build waits on are charged to that build.
///
/// # Errors
/// On a database error.
pub async fn drop_unneeded_renders(build_id: i64) -> laravel::Result<()> {
    let id = build_id;
    db::query!(
        "UPDATE renders SET state = 'failed', error = 'its build ran out of credits', updated_at = now() \
         WHERE state = 'queued' AND id IN (SELECT render_id FROM snapshots WHERE build_id = {id}) \
           AND NOT EXISTS (SELECT 1 FROM snapshots s JOIN builds b ON b.id = s.build_id \
             WHERE s.render_id = renders.id AND s.build_id <> {id} AND b.state IN ('receiving', 'processing'))"
    )
    .update()
    .await?;
    // A render another build still waits for stays queued, and that build pays for its pages: this one is charged now,
    // without them.
    db::query!(
        "UPDATE renders SET made_by_build_id = (SELECT MIN(s.build_id) FROM snapshots s JOIN builds b ON b.id = s.build_id \
           WHERE s.render_id = renders.id AND s.build_id <> {id} AND b.state IN ('receiving', 'processing')) \
         WHERE state = 'queued' AND made_by_build_id = {id}"
    )
    .update()
    .await?;
    Ok(())
}

/// Files [`compare_now`] downloads at a time to fingerprint them: it runs in the web process, where each file in flight
/// is held whole.
const WEB_FINGERPRINT_CONCURRENCY: usize = 2;

/// Compare some of a build's snapshots now, before it's finalized: a local run checks each test's snapshots as the test
/// makes them. Snapshots whose files haven't arrived or whose PDFs are still rendering come back `pending`; ask again.
/// Finalizing compares everything again, so these results are never the final word.
///
/// # Errors
/// `Ok(Err(message))` when the organization is out of credits; `Err` on a database or storage error.
pub async fn compare_now(
    build: &Build,
    store: &BlobStore,
    renderer_version: &str,
    wanted: &[(String, String)],
) -> laravel::Result<Result<Vec<Snapshot>, String>> {
    let project = Project::find_or_fail(build.project_id).await?;
    if build.state == "receiving" {
        let org = Organization::find_or_fail(project.organization_id).await?;
        if credits::out_of_credits_for(&org, Spender::for_build(&project, build)).await? {
            return Ok(Err(format!(
                "{} is out of VisualCI credits, so snapshots can't be compared: its billing page has the fix (the \
                 build's `blocked` says more)",
                org.name
            )));
        }
    }
    let settings = match BuildSettings::new(&project, build) {
        Ok(s) => s,
        Err(invalid) => return Ok(Err(invalid.to_string())),
    };
    let mut snapshots: Vec<Snapshot> = super::snapshots::of_build(build.id)
        .await?
        .into_iter()
        .filter(|s| wanted.iter().any(|(n, p)| *n == s.name && *p == s.platform))
        .collect();
    if build.state != "receiving" {
        return Ok(Ok(snapshots));
    }
    let needed: Vec<String> =
        snapshots.iter().filter(|s| s.render_id.is_none()).filter_map(|s| s.source_blob.clone()).collect();
    let missing = super::blobs::confirm_uploads(store, &needed).await?;
    // In the web process: a couple of files in flight, not a worker's eight (sc-10076).
    super::compare_images::fill_image_fingerprints(&mut snapshots, &missing, store, WEB_FINGERPRINT_CONCURRENCY)
        .await?;
    let (resolved, _) = baselines::resolve(build, &project).await?;
    let mut out = Vec::with_capacity(snapshots.len());
    for mut snapshot in snapshots {
        if snapshot.source_blob.as_ref().is_some_and(|b| missing.contains(b)) {
            out.push(snapshot);
            continue;
        }
        if snapshot.kind == "document" {
            if snapshot.render_id.is_none() {
                let key = settings.renderer_key(&snapshot.name, snapshot.engine.as_deref(), renderer_version);
                let render = queue_render(project.id, &key, &mut snapshot).await?;
                let render_id = Some(render.id);
                update!(snapshot { render_id }).await?;
            }
            let render = Render::find_or_fail(snapshot.render_id.unwrap_or_default()).await?;
            match render.state.as_str() {
                "done" => fill_document_fingerprint(&mut snapshot).await?,
                "failed" => {
                    let error = super::renders::failure_shown(&render);
                    mark_failed(&mut snapshot, &error).await?;
                    out.push(snapshot);
                    continue;
                }
                _ => {
                    out.push(snapshot);
                    continue;
                }
            }
        }
        let key = (snapshot.name.clone(), snapshot.platform.clone());
        let row = resolved.get(&key).and_then(|r| r.row.as_ref().map(|row| row.id));
        let base = match resolved.get(&key) {
            Some(r) => match redraw_base(&settings, renderer_version, &snapshot, &r.snapshot).await? {
                Redraw::Ready(b) => Some(*b),
                Redraw::Waiting => {
                    out.push(snapshot);
                    continue;
                }
            },
            None => None,
        };
        match compare(&mut snapshot, store, &settings, base.as_ref()).await {
            Ok(()) => super::drift::set_baseline_id(&mut snapshot, row).await?,
            Err(e) => {
                tracing::warn!(build = build.id, snapshot = snapshot.id, error = %e, "comparing a snapshot early failed")
            }
        }
        out.push(snapshot);
    }
    // Charge for what this did (snapshot checks, diffs, pages drawn); finalizing charges only the rest.
    charge(build).await?;
    Ok(Ok(out))
}
