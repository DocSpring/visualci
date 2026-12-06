//! Processing a finalized build: confirm its uploads, wait for its renders, compare each snapshot with its baseline,
//! carry forward or source what it didn't send, conclude, and charge.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db;
use laravel::model::update;
use visualci_core::manifest::{self, Entry};

use super::baselines::{self, Resolved};
use super::boxed;
use super::build_settings::{BuildSettings, CONFIG_INVALID, ConfigInvalid, Source};
use super::builds::{
    CREDITS_PER_GROUP_CHECK, CREDITS_PER_IMAGE_DIFF, CREDITS_PER_RENDERED_PAGE, CREDITS_PER_SNAPSHOT_CHECK,
    CREDITS_PER_TEXT_DIFF, EMPTY_BUILD, Stats,
};
use super::compare::{compare, mark_failed, record_config_change};
use super::credits::{self, Spender};
use super::groups::{self, Candidate};
use super::snapshots::{CONFIG_PLATFORM, is_change, is_config_item};
use crate::events::{BuildStoppedForCredits, CreditsRanOut};
use crate::models::{Build, Organization, Project, Render, Snapshot};
use crate::storage::BlobStore;

/// A local run the expiry finished keeps saying so.
pub const LOCAL_FINISHED: &str = "Local run, finished without `visualci build finalize`: nothing new arrived for an \
hour, so VisualCI compared what it had, as a subset (nothing counts as removed). `visualci test -- <command>` \
finalizes a run when it ends.";

/// `error_code` of a build that wasn't compared because its organization had no credits left.
pub const OUT_OF_CREDITS: &str = "out_of_credits";

/// What a build used, by kind of work.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Usage {
    pub snapshot_checks: i64,
    pub text_diffs: i64,
    pub image_diffs: i64,
    pub rendered_pages: i64,
    /// Base pages drawn again only because VisualCI's renderer was upgraded: listed, never charged.
    #[serde(default)]
    pub renderer_update_pages: i64,
    /// Groups that matched their baselines, or 1 for a whole-manifest match.
    #[serde(default)]
    pub groups_checked: i64,
}

impl Usage {
    #[must_use]
    pub fn credits(&self) -> i64 {
        self.snapshot_checks * CREDITS_PER_SNAPSHOT_CHECK
            + self.groups_checked * CREDITS_PER_GROUP_CHECK
            + self.text_diffs * CREDITS_PER_TEXT_DIFF
            + self.image_diffs * CREDITS_PER_IMAGE_DIFF
            + self.rendered_pages * CREDITS_PER_RENDERED_PAGE
    }

    /// "120 snapshots checked, 2 image diffs, 3 pages drawn", leaving out what's zero.
    #[must_use]
    pub fn describe(&self) -> String {
        let plural = |n: i64, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
        [
            (self.snapshot_checks, "snapshot checked", "snapshots checked"),
            (self.groups_checked, "group checked", "groups checked"),
            (self.text_diffs, "text diff", "text diffs"),
            (self.image_diffs, "image diff", "image diffs"),
            (self.rendered_pages, "page drawn", "pages drawn"),
            (
                self.renderer_update_pages,
                "page redrawn (renderer update, not charged)",
                "pages redrawn (renderer update, not charged)",
            ),
        ]
        .into_iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| plural(n, one, many))
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// Hold the build's advisory lock until the transaction ends. Only short transactions take it: charging, concluding,
/// and reviews, which must not interleave with a conclusion. A whole processing run holds [`exclusive`] instead.
///
/// # Errors
/// On a database error.
pub async fn lock(build_id: i64) -> laravel::Result<()> {
    // 1447249201 is "VCI1": a namespace for VisualCI's build locks.
    db::query!("SELECT pg_advisory_xact_lock(1447249201, ({build_id} % 2147483647)::int)").select().await?;
    Ok(())
}

/// How long [`exclusive`] holds a build without hearing from its run. A live run renews it every
/// [`HEARTBEAT_SECONDS`]; a run that ends releases it, and one whose worker was killed (a deploy, an out-of-memory
/// kill) stops renewing it, so the build is free again within this time and the sweep runs it again. (A lock held for a
/// whole run's timeout kept a killed run's build stuck for 20 minutes.)
pub const HOLD_SECONDS: i64 = 60;

/// How often a run renews its hold on the build.
const HEARTBEAT_SECONDS: u64 = 15;

/// How long the note to run a build again lasts ([`run`]): longer than any run.
const AGAIN_MINUTES: i64 = 20;

/// How long a processing job waits for another run of the same build. Then it leaves that run a note to process the
/// build again when it's done ([`exclusive`]), rather than hold a worker while it waits.
pub const JOB_WAIT_SECONDS: i64 = 10;

/// How many runs of a build may die before it fails (`ProcessBuild`'s tries): a build whose runs keep killing their
/// worker (out of memory, VISUALCI-PROD-SERVER-6) fails saying so, rather than retrying for ever or failing with the
/// queue's "attempted more than its tries allow".
pub const RUNS: u32 = 3;

/// The mark a run leaves on its build while it works, inside [`exclusive`]: a run that finds it there when it takes the
/// build knows the run before it never finished, and its worker died (ran out of memory, or was killed) while holding
/// the build, since a live run would still hold it. A run that ends clears it ([`RunMark::end`]), and so does one whose
/// future is dropped (the job's timeout, a panic: [`RunMark`]'s drop), so only a worker that dies leaves it.
fn running_key(build_id: i64) -> String {
    format!("builds.process-running:{build_id}")
}

/// How many runs of the build died before finishing ([`running_key`]).
fn died_key(build_id: i64) -> String {
    format!("builds.process-died:{build_id}")
}

/// How long the marks last: longer than any run and its retries.
const RUN_MARK_HOURS: i64 = 24;

/// A run's mark on its build ([`running_key`]), from [`note_run_start`]. [`RunMark::end`] clears it when the run ends.
/// Dropped without that (the job's timeout drops the run's future, and so does a panic), it clears the mark in a task
/// of its own: the run was cut off, its worker didn't die. Only a worker that dies (out of memory, SIGKILL) runs no
/// drop, and leaves the mark for the next run to count.
#[must_use = "end the run with `RunMark::end`"]
pub struct RunMark {
    build_id: i64,
    context: Option<laravel::context::Context>,
}

impl RunMark {
    /// The run ended: it finished, waits for renders, stopped for a deploy, or failed and failed the build. It didn't
    /// die. `concluded`: the build is done with, so the count of runs that died starts again.
    ///
    /// # Errors
    /// On a cache error.
    pub async fn end(mut self, concluded: bool) -> laravel::Result<()> {
        self.context = None;
        laravel::cache::forget(&running_key(self.build_id)).await?;
        if concluded {
            laravel::cache::forget(&died_key(self.build_id)).await?;
        }
        Ok(())
    }
}

impl Drop for RunMark {
    fn drop(&mut self) {
        let Some(context) = self.context.take() else { return };
        let build_id = self.build_id;
        tracing::warn!(build_id, "a run processing this build was cut off (the job's timeout, or a panic)");
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        runtime.spawn(context.scope(async move {
            if let Err(e) = laravel::cache::forget(&running_key(build_id)).await {
                tracing::warn!(build_id, error = %e, "clearing a cut-off run's mark failed");
            }
        }));
    }
}

/// Note that a run took the build, while holding it ([`exclusive`]). Returns how many runs before it died without
/// finishing, counting the one just before when it left its mark ([`running_key`]), and this run's mark.
///
/// # Errors
/// On a cache error.
pub async fn note_run_start(build_id: i64) -> laravel::Result<(i64, RunMark)> {
    use laravel::time::ToSpan;
    let mut died = laravel::cache::get::<i64>(&died_key(build_id)).await?.unwrap_or(0);
    if laravel::cache::pull::<bool>(&running_key(build_id)).await?.is_some() {
        died += 1;
        laravel::cache::put(&died_key(build_id), died, RUN_MARK_HOURS.hours()).await?;
        tracing::warn!(
            build_id,
            died,
            "the previous run processing this build never finished: its worker ran out of memory or was killed"
        );
    }
    laravel::cache::put(&running_key(build_id), true, RUN_MARK_HOURS.hours()).await?;
    Ok((died, RunMark { build_id, context: laravel::context::Context::current() }))
}

fn died_message(number: i32, died: i64) -> String {
    let times = if died == 1 { "once".to_string() } else { format!("{died} times") };
    format!("the worker ran out of memory (or was killed) processing build #{number}, {times}")
}

/// What `ProcessBuild` does past its [`RUNS`] tries ([`give_up`]).
#[derive(Debug, PartialEq, Eq)]
pub enum GaveUp {
    /// Its runs' workers died: the build failed with this error, which the job fails with too.
    Died(String),
    /// Its tries ran out without a worker dying (errors before the run took the build, such as the database being
    /// down): the build is left processing for the sweep to run again, as it was before the tries counted deaths, and
    /// the job fails with this error.
    Tries(String),
    /// Nothing to do: the build isn't processing any more, or another run is processing it now.
    Nothing,
}

/// The try past [`RUNS`]: fail the build when its runs' workers died ([`note_run_start`]), saying so; otherwise leave it
/// for the sweep. Waits [`JOB_WAIT_SECONDS`] for the build, as [`run`] does: a dead run's hold may not have lapsed yet.
///
/// # Errors
/// On a database or cache error.
pub async fn give_up(build_id: i64) -> laravel::Result<GaveUp> {
    // Under the build's processing lock: a run another job started meanwhile is live, and is left to finish.
    let out = exclusive(build_id, JOB_WAIT_SECONDS, || async move {
        let Some(mut build) = Build::find(build_id).await? else { return Ok(GaveUp::Nothing) };
        if build.state != "processing" {
            return Ok(GaveUp::Nothing);
        }
        let mut died = laravel::cache::get::<i64>(&died_key(build_id)).await?.unwrap_or(0);
        // The last run's mark: it died too (it no longer holds the build, so it isn't running).
        if laravel::cache::get::<bool>(&running_key(build_id)).await?.is_some() {
            died += 1;
        }
        if died == 0 {
            return Ok(GaveUp::Tries(format!(
                "processing build #{} was tried more than its {RUNS} tries allow, without a worker dying: it's left \
                 processing for the sweep",
                build.number
            )));
        }
        laravel::cache::forget(&running_key(build_id)).await?;
        laravel::cache::forget(&died_key(build_id)).await?;
        let message = died_message(build.number, died);
        let error = Some(message.clone());
        update!(build { state: "failed", error }).await?;
        Ok(GaveUp::Died(message))
    })
    .await;
    let gave_up = match out {
        Err(e) if e.is::<laravel::cache::LockTimeout>() => return Ok(GaveUp::Nothing),
        other => other?,
    };
    if matches!(gave_up, GaveUp::Died(_)) {
        Box::pin(crate::events::BuildChanged { build_id }.dispatch().into_future()).await?;
    }
    Ok(gave_up)
}

/// The note a job leaves when another run holds the build: run it again once that run is done.
fn again_key(build_id: i64) -> String {
    format!("builds.process-again:{build_id}")
}

/// Run `work` while holding the build's processing lock, waiting up to `wait_seconds` for it (0 tries once): one
/// worker (or one early comparison, or the demo reset) works on a build at a time. The lock is a row in the cache
/// store, taken and released in statements of their own, so the work runs outside any transaction: its downloads,
/// decoding and diffing hold no database connection and no row locks, and its writes commit as they go (an upload
/// registering the same blob never waits for a run). Released when `work` ends, fails or is dropped. After releasing
/// it, a job that gave up waiting meanwhile is queued again.
///
/// # Errors
/// [`laravel::cache::LockTimeout`] when another run holds the build for longer than `wait_seconds`, or `work`'s error.
pub async fn exclusive<T, F, Fut>(build_id: i64, wait_seconds: i64, work: F) -> laravel::Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = laravel::Result<T>>,
{
    let timing = Hold { seconds: HOLD_SECONDS, heartbeat: std::time::Duration::from_secs(HEARTBEAT_SECONDS) };
    boxed(|| exclusive_with(build_id, wait_seconds, timing, work)).await
}

/// How long [`exclusive`] holds a build, and how often it renews the hold. Tests use shorter ones.
#[derive(Clone, Copy, Debug)]
pub struct Hold {
    pub seconds: i64,
    pub heartbeat: std::time::Duration,
}

/// The name of a build's processing lock ([`exclusive`]).
fn processing_lock_name(build_id: i64) -> String {
    format!("builds.process:{build_id}")
}

/// A build's processing lock, to see whether a run holds it.
fn processing_lock(build_id: i64) -> laravel::Result<laravel::cache::Lock> {
    use laravel::time::ToSpan;
    laravel::cache::lock(&processing_lock_name(build_id), 1.seconds())
}

/// [`exclusive`] with its timing given.
///
/// # Errors
/// As [`exclusive`].
pub async fn exclusive_with<T, F, Fut>(build_id: i64, wait_seconds: i64, hold: Hold, work: F) -> laravel::Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = laravel::Result<T>>,
{
    use laravel::time::ToSpan;
    let lock = laravel::cache::lock(&processing_lock_name(build_id), hold.seconds.seconds())?;
    let out = lock
        .block(wait_seconds.seconds())
        .get(|| async {
            // Renew the hold while the work runs, so it lapses soon after a killed worker stops renewing it.
            let heartbeat = async {
                loop {
                    tokio::time::sleep(hold.heartbeat).await;
                    match lock.refresh().await {
                        Ok(true) => {}
                        Ok(false) => tracing::warn!(build_id, "the build's processing lock lapsed during a run"),
                        Err(e) => tracing::warn!(build_id, error = %e, "renewing the build's processing lock failed"),
                    }
                }
            };
            let work = work();
            tokio::pin!(heartbeat, work);
            loop {
                tokio::select! {
                    out = &mut work => break out,
                    _ = &mut heartbeat => {}
                }
            }
        })
        .await;
    if !matches!(&out, Err(e) if e.is::<laravel::cache::LockTimeout>())
        && laravel::cache::pull::<bool>(&again_key(build_id)).await?.is_some()
    {
        Box::pin(crate::jobs::process_build::ProcessBuild { build_id }.dispatch().into_future()).await?;
    }
    out
}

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
    Box::pin(charge(&build)).await?;
    // Out of credits part-way (a large build's pages): stop here rather than draw the rest. Outside any transaction,
    // so billing's listeners (an automatic reload charges the card) run on committed data.
    Ok(Some(stop_if_out_of_credits(Build::find_or_fail(id).await?).await?))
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
            return Err(laravel::Error::msg(died_message(build.number, died)));
        }
        let out = boxed(|| process(build, store, renderer_version)).await;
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

/// [`run`]'s last step, on how processing went: finish a concluded build, queue again one a shutdown stopped, and fail
/// one that failed.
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
        Err(e) if e.is::<super::shutdown::Stopped>() => {
            // The build's lock is released (`exclusive` has returned), so the next worker takes it straight away.
            tracing::info!(build_id = id, "stopped for a shutdown; queued the build again");
            Box::pin(crate::jobs::process_build::ProcessBuild { build_id: id }.dispatch().into_future()).await?;
        }
        Err(e) => {
            tracing::error!(build_id = id, error = %e, "processing a build failed");
            let error = Some(e.to_string());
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
    if !credits::out_of_credits_for(&org, Spender::of(&project)).await? {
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

/// A bundle upload of the build was refused (`domain::bundles`): the build fails with the reason, and nothing it sent
/// in that bundle was stored.
async fn fail_for_bundle(mut build: Build, error: String) -> laravel::Result<()> {
    let completed_at = Some(laravel::now().timestamp());
    update!(build {
        state: "failed",
        conclusion: Some("failed".to_string()),
        review_state: "none",
        error_code: Some(BUNDLE_REFUSED.to_string()),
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
    let head_key = settings.renderer_key(head.engine.as_deref(), renderer_version);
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

/// What a subset CI build at a merge commit takes from the pull requests merged there instead of carrying its
/// baselines forward ([`from_merges`]).
#[derive(Default)]
struct FromMerges {
    /// The snapshots they changed or added without a review: carried in place of the baseline, compared with it.
    carried: HashMap<Key, Snapshot>,
    /// The baselines they removed without a review.
    removed: HashSet<Key>,
    /// Document bases drawn the way the pull request's render was ([`redraw_like`]).
    bases: HashMap<Key, Snapshot>,
    /// The pull request build each of those came from: the one that sent that version.
    from: HashMap<Key, i64>,
    /// Those builds, in the order they were first used.
    builds: Vec<Build>,
    warnings: Vec<String>,
    /// A pull request's build at its head commit is still running: the build waits for it ([`MERGE_WAIT_MINUTES`]).
    waiting: bool,
    /// It waited that long in vain and took an earlier build's versions: it waits for a review whatever they are.
    hold: bool,
    /// Every snapshot a merged pull request's build said something about (changed, removed, unchanged, approved or
    /// failed): there the pull request's head stands, and the branch's own unreviewed version of it doesn't carry
    /// (`reruns::unreviewed_carry`).
    touched: HashSet<Key>,
}

/// How long a CI build at a merge commit waits for a merged pull request's build at its head commit to finish before
/// it takes the pull request's newest finished build instead (and waits for a review). Well within
/// [`GIVE_UP_AFTER_HOURS`]; while it waits, the sweep runs it again every few minutes ([`RESTART_AFTER_MINUTES`]),
/// and the head build's finishing runs it at once ([`wake_merge_builds`]).
pub const MERGE_WAIT_MINUTES: i32 = 60;

/// The CI builds at merge commits that wait for this build, a merged pull request's build at its head commit
/// ([`from_merges`]): run them again now it has finished.
async fn wake_merge_builds(build_id: i64) -> laravel::Result<()> {
    let waiting: Vec<i64> = db::query!(
        "SELECT w.id FROM builds b \
         JOIN merges m ON m.project_id = b.project_id AND m.head_branch = b.branch AND m.head_sha = b.commit_sha \
         JOIN builds w ON w.project_id = m.project_id AND w.branch = m.base_branch AND w.commit_sha = m.merge_commit \
           AND w.mode = 'ci' AND w.name = b.name AND w.environment = b.environment AND w.state = 'processing' \
         WHERE b.id = {build_id} AND b.mode = 'ci'"
    )
    .select_as()
    .await?;
    for id in waiting {
        Box::pin(crate::jobs::process_build::ProcessBuild { build_id: id }.dispatch().into_future()).await?;
    }
    Ok(())
}

/// A version a merged pull request approved after its merge was recorded (so `record_merge` didn't copy it), carried
/// as a change at the merge commit, is approved here too: its pull request approved that exact content, so it needs no
/// second review. The approval is recorded under the pull request's review (who approved it, and when).
async fn approve_merged(build: &Build, merge: &FromMerges) -> laravel::Result<()> {
    let id = build.id;
    for ((name, platform), theirs) in &merge.carried {
        if theirs.review.as_deref() != Some("approved") {
            continue;
        }
        let (name, platform) = (name.as_str(), platform.as_str());
        let row = Snapshot::query()
            .filter(Snapshot::build_id.eq(id) & Snapshot::name.eq(name) & Snapshot::platform.eq(platform))
            .first()
            .await?;
        let Some(mut row) = row.filter(|r| is_change(r) && r.review.as_deref() != Some("approved")) else { continue };
        let theirs_id = theirs.id;
        let by = db::query!(
            "SELECT approved_by, review_id FROM baselines WHERE snapshot_id = {theirs_id} ORDER BY id DESC LIMIT 1"
        )
        .select()
        .await?;
        let (approved_by, review_id): (Option<i64>, Option<i64>) = match by.first() {
            Some(r) => (r.try_get("approved_by")?, r.try_get("review_id")?),
            None => (None, None),
        };
        // Only while its approver may still approve here, as for a carried approval
        let project = crate::models::Project::find_or_fail(build.project_id).await?;
        if !super::approvers::still_approves(&project, approved_by, review_id).await? {
            continue;
        }
        baselines::record(build, &[&row], approved_by, review_id, "merged").await?;
        let review = Some("approved".to_string());
        update!(row { review }).await?;
    }
    Ok(())
}

/// A pull request's version of a snapshot holds what the baseline does: the same fingerprint and settings. A document's
/// render may differ (another renderer drew it); its fingerprint says whether the document did.
fn same_as_base(theirs: &Snapshot, base: &Snapshot) -> bool {
    let mut theirs = theirs.clone();
    theirs.render_id = base.render_id;
    groups::same_content(&theirs, base)
}

fn display_key(key: &Key) -> String {
    if key.1.is_empty() { key.0.clone() } else { format!("{} ({})", key.0, key.1) }
}

/// At a merge commit, a subset CI build's snapshots that CI skipped are the merged pull requests': their jobs ran on
/// their branches (CI skips them here, their inputs unchanged since). What a pull request itself changed, added or
/// removed there without a review comes from its builds up to its head commit (`baselines::merged_snapshots`), to be
/// compared with this branch's baseline and wait for a review here, instead of the old baseline silently standing
/// (DocSpring PR #1326, builds 147 and 159). Only snapshots carried because CI skipped them: never one the build sent,
/// nor one in a group or manifest the client matched with the baseline, which shows the merge commit holds the
/// baseline. With several pull requests merged at one commit, each counts for its own; where two disagree, the newest
/// merge's version stands and the build says so.
async fn from_merges(
    build: &Build,
    carry: &groups::Carry,
    sent: &HashSet<Key>,
    base_snapshots: &HashMap<Key, Snapshot>,
) -> laravel::Result<FromMerges> {
    let mut out = FromMerges::default();
    if !build.subset {
        return Ok(out);
    }
    let mut failed: Vec<String> = Vec::new();
    for pr in baselines::merged_prs(build).await? {
        if let Some(unfinished) = &pr.unfinished {
            let (id, minutes) = (build.id, MERGE_WAIT_MINUTES);
            let still_waiting: Option<bool> = db::query!(
                "SELECT COALESCE(finalized_at, created_at) > now() - make_interval(mins => {minutes}) FROM builds \
                 WHERE id = {id}"
            )
            .scalar()
            .await?;
            if still_waiting.unwrap_or(false) {
                out.waiting = true;
                return Ok(out);
            }
            let used = pr.build.as_ref().map_or_else(
                || "none of its builds".to_string(),
                |b| format!("build #{}, of an earlier commit", b.number),
            );
            out.warnings.push(format!(
                "Build #{} of {}, at the pull request's last commit, hadn't finished {MERGE_WAIT_MINUTES} minutes \
                 after this build, so what the pull request merged at this commit is taken from {used}, and this \
                 build waits for a review.",
                unfinished.number, pr.head_branch
            ));
            out.hold = true;
        }
        if pr.build.is_none() {
            continue;
        }
        let mut theirs: Vec<(Key, Snapshot)> = baselines::merged_snapshots(build, &pr).await?.into_iter().collect();
        theirs.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, theirs) in theirs {
            // An approved version is carried too: one `record_merge` copied is the baseline already (same as base,
            // below), and one approved after the merge is approved here as well (`approve_merged`).
            if sent.contains(&key) || carry.covers(&key.0) {
                continue;
            }
            out.touched.insert(key.clone());
            // The build that sent this version (or compared it), which the build's warnings name.
            let source = match out.builds.iter().find(|b| b.id == theirs.build_id) {
                Some(b) => b.clone(),
                None => {
                    let b = Build::find_or_fail(theirs.build_id).await?;
                    out.builds.push(b.clone());
                    b
                }
            };
            let base = base_snapshots.get(&key);
            let removal = match theirs.state.as_str() {
                "changed" | "added" if !base.is_some_and(|b| same_as_base(&theirs, b)) => false,
                "removed" if base.is_some() => true,
                "failed" => {
                    failed.push(format!("{} (build #{} of {})", display_key(&key), source.number, source.branch));
                    continue;
                }
                _ => continue,
            };
            if let Some(other) = out.from.get(&key).and_then(|id| out.builds.iter().find(|b| b.id == *id)) {
                let agree = if removal {
                    out.removed.contains(&key)
                } else {
                    out.carried.get(&key).is_some_and(|o| same_as_base(&theirs, o))
                };
                if !agree {
                    out.warnings.push(format!(
                        "{} differs between build #{} of {} and build #{} of {}, pull requests both merged at this \
                         commit: this build takes #{}'s, from the later merge.",
                        display_key(&key),
                        other.number,
                        other.branch,
                        source.number,
                        source.branch,
                        other.number
                    ));
                }
                continue;
            }
            out.from.insert(key.clone(), source.id);
            if removal {
                out.removed.insert(key);
            } else {
                out.carried.insert(key, theirs);
            }
        }
    }
    if !failed.is_empty() {
        out.warnings.push(format!(
            "{} failed in the pull request merged at this commit, so {} this branch's baseline here: {}.",
            if failed.len() == 1 { "One snapshot" } else { "Some snapshots" },
            if failed.len() == 1 { "it keeps" } else { "they keep" },
            failed.join(", ")
        ));
    }
    Ok(out)
}

/// Record which approval row a snapshot was compared with (for "approved locally by …").
async fn set_baseline_id(snapshot: &mut Snapshot, row: Option<i64>) -> laravel::Result<()> {
    if snapshot.baseline_id != row {
        update!(snapshot { baseline_id: row }).await?;
    }
    Ok(())
}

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

/// Images sent without a fingerprint (sc-8999) take their blob's pixel fingerprint before anything compares them,
/// computed from the file (and kept on the blob, [`super::blobs::image_infos`]) where the blob has none yet: a new file,
/// or a re-encoded one with the same pixels, which stays its own blob under its own hash. Each file is decoded once,
/// outside any transaction, and the snapshots are updated in one statement. A file that isn't an image fails its
/// snapshots, as comparing it would.
///
/// # Errors
/// On a database or storage error.
async fn fill_image_fingerprints(
    snapshots: &mut [Snapshot],
    missing: &[String],
    store: &BlobStore,
    concurrency: usize,
) -> laravel::Result<()> {
    let needs = |s: &Snapshot| {
        s.kind == "image"
            && s.source_fingerprint.is_empty()
            && !matches!(s.state.as_str(), "failed" | "removed")
            && s.source_blob.as_ref().is_some_and(|b| !missing.contains(b))
    };
    let mut shas: Vec<String> = snapshots.iter().filter(|s| needs(s)).filter_map(|s| s.source_blob.clone()).collect();
    if shas.is_empty() {
        return Ok(());
    }
    shas.sort_unstable();
    shas.dedup();
    let mut found: HashMap<String, Result<String, String>> = HashMap::new();
    let mut unread = Vec::new();
    for chunk in shas.chunks(10_000) {
        for blob in crate::models::Blob::query().filter(crate::models::Blob::sha256.is_in(chunk.to_vec())).get().await?
        {
            match blob.pixel_fingerprint.clone() {
                Some(fp) => {
                    found.insert(blob.sha256.clone(), Ok(fp));
                }
                None => unread.push(blob),
            }
        }
    }
    // New files are downloaded a few at a time and decoded off the runtime's threads (incident, 4 Dec 2026: one at a
    // time on the runtime, a new project's first build held the only worker for minutes).
    for (sha, info) in super::blobs::image_infos_at(unread, store, concurrency).await? {
        found.insert(sha, info.map(|(fp, _, _)| fp));
    }
    let mut rows: Vec<(i64, String)> = Vec::new();
    for snapshot in snapshots.iter_mut().filter(|s| needs(s)) {
        match snapshot.source_blob.as_ref().and_then(|b| found.get(b)) {
            Some(Ok(fp)) => {
                snapshot.source_fingerprint.clone_from(fp);
                rows.push((snapshot.id, fp.clone()));
            }
            Some(Err(e)) => mark_failed(snapshot, &format!("the image couldn't be read: {e}")).await?,
            None => mark_failed(snapshot, "the file was never uploaded").await?,
        }
    }
    for chunk in rows.chunks(10_000) {
        db::query!(
            "UPDATE snapshots s SET source_fingerprint = v.fingerprint, updated_at = now() \
             FROM (VALUES {...chunk(0, 1)}) AS v (id, fingerprint) WHERE s.id = v.id"
        )
        .update()
        .await?;
    }
    Ok(())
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
    // It carried a change from the branch's previous build, which never finished: it waits for a review.
    let hold = unreviewed.as_ref().is_some_and(|u| u.unfinished.is_some()) || bases.merge.hold;
    let concluded = boxed(|| settle(build.id, &project.default_branch, base_build_id, has_base, hold, warnings)).await;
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
            fail_for_bundle(build.clone(), error).await?;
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
    fill_image_fingerprints(&mut snapshots, &missing, cx.store, concurrency).await?;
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
                let key = cx.settings.renderer_key(snapshot.engine.as_deref(), cx.renderer_version);
                let render = queue_render(cx.settings.project.id, &key, snapshot).await?;
                let render_id = Some(render.id);
                update!(snapshot { render_id }).await?;
            }
            let render = Render::find_or_fail(snapshot.render_id.unwrap_or_default()).await?;
            match render.state.as_str() {
                "done" => fill_document_fingerprint(snapshot).await?,
                "failed" => {
                    let error = format!("rendering failed: {}", render.error.unwrap_or_default());
                    mark_failed(snapshot, &error).await?;
                }
                _ => waiting = true,
            }
        } else if blob_missing {
            mark_failed(snapshot, "the file was never uploaded").await?;
        }
    }
    if !waiting {
        // Every image's size and fingerprint, read several at once before the comparison reads each in turn; only on
        // the run that compares, not on each wait for a render (a file that won't decode would be read every time).
        let reading = std::time::Instant::now();
        let images =
            snapshots.iter().filter(|s| s.kind == "image" && !matches!(s.state.as_str(), "failed" | "removed"));
        let shas = images.filter_map(|s| s.source_blob.clone()).filter(|b| !missing.contains(b)).collect();
        super::blobs::fill_infos(shas, cx.store, concurrency).await?;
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
            return Err(super::shutdown::Stopped.into());
        }
        compared += page_counts.get(&snapshot.id).copied().unwrap_or(1).max(1);
        if compared >= next_check {
            next_check = compared + CREDIT_CHECK_EVERY;
            if boxed(|| stop_part_way(cx.build)).await? {
                return Ok(None);
            }
        }
        let key = (snapshot.name.clone(), snapshot.platform.clone());
        match boxed(|| compare(&mut snapshot, cx.store, cx.settings, base_snapshots.get(&key))).await {
            Ok(()) => set_baseline_id(&mut snapshot, bases.baseline_rows.get(&key).copied()).await?,
            Err(e) => {
                tracing::warn!(build = id, snapshot = snapshot.id, error = %e, "comparing a snapshot failed");
                mark_failed(&mut snapshot, &format!("comparison failed: {e}")).await?;
            }
        }
    }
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
        warnings.push(super::reruns::unreviewed_carry_warning(u.rows.len(), u.number));
    }
    if let Some(number) = unreviewed.and_then(|u| u.unfinished) {
        warnings.push(super::reruns::unfinished_previous_warning(number));
    }
    let rows = super::snapshots::of_build(id).await?;
    // What the merged pull requests brought that comes out as a change here, by the build it came from.
    for pr_build in &merge.builds {
        let n = rows
            .iter()
            .filter(|s| is_change(s) && merge.from.get(&(s.name.clone(), s.platform.clone())) == Some(&pr_build.id))
            .count();
        if n > 0 {
            warnings.push(format!(
                "{n} {} this run didn't send {} from build #{} of {}, the pull request merged at this commit: its jobs \
                 ran there, and {} compared with this branch's baseline here.",
                if n == 1 { "snapshot" } else { "snapshots" },
                if n == 1 { "is" } else { "are" },
                pr_build.number,
                pr_build.branch,
                if n == 1 { "its change is" } else { "its changes are" },
            ));
        }
    }
    warnings.append(&mut merge.warnings);
    let names: Vec<String> = rows.into_iter().map(|s| s.name).collect();
    if settings.scoped_rules().0 == Source::File {
        for rule in settings.unmatched_rules(names.iter().map(String::as_str)) {
            warnings.push(format!(
                "The ignore rule for {:?} in visualci.yml matched no snapshot in this build. Globs match snapshot \
                 names as VisualCI shows them, without the root of the uploaded path.",
                rule.snapshots
            ));
        }
    }
    // Compare the settings with the anchor's approved ones: when the anchor's own visualci.yml item wasn't approved,
    // with the settings that item was compared with.
    if let Some(a) = anchor.as_ref() {
        let base = approved_settings_build(a.clone()).await?;
        // A base whose own file no longer validates can't say what it hid: compare with the project's settings, and
        // say so in the build's warnings.
        let base_settings = BuildSettings::new(project, &base).unwrap_or_else(|invalid| {
            warnings.push(format!(
                "Build #{}'s visualci.yml, which this build's settings are compared with, no longer validates ({}), \
                 so they were compared with the project's settings instead.",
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

    // A local run the expiry finished keeps saying so.
    let earlier: Vec<String> = serde_json::from_value(build.warnings.clone()).unwrap_or_default();
    if earlier.iter().any(|w| w == LOCAL_FINISHED) {
        warnings.push(LOCAL_FINISHED.to_string());
    }
    // So does a build an empty rerun finalized.
    warnings.extend(earlier.iter().filter(|w| w.starts_with(super::reruns::ADOPTED_PREFIX)).cloned());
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
    Box::pin(db::transaction(async |_| {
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
        groups::source_unchanged(&build).await?;
        // Changes this branch already approved in an earlier build, content for content (after a rebase).
        super::carried_approvals::apply(&build).await?;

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
/// the branch's previous build's unapproved version of it, or at a merge commit the pull request's version of it
/// (changed, or added when there's no base).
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
    // A second run of this processing (the job retried after a run that stopped part-way) finds the row there
    // already: it compares it again only when that run stopped before comparing it.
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
    if let Err(e) = boxed(|| compare(&mut carried, store, settings, base)).await {
        tracing::warn!(build = id, snapshot = carried.id, error = %e, "carrying a snapshot forward failed");
        mark_failed(&mut carried, &format!("comparison failed: {e}")).await?;
    }
    Ok(())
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
    // Nothing becomes a baseline unreviewed. Only a CI build on the default branch with nothing to compare against
    // (the project's first) is approved as it is. Another branch's first build waits for review: its approvals reach
    // the default branch only when its pull request merges (`baselines::record_merge`). A local run's changes always
    // wait for review: approving one sets the baseline for its branch and environment.
    let first_on_default = build.mode == "ci" && !has_base && build.branch == default_branch;
    // A carried (or removed) change the branch's previous build had rejected keeps its rejection
    // (`reruns::keep_rejections`): carried approvals are the only other review a build being concluded has.
    let rejected = all.iter().any(|s| is_change(s) && s.review.as_deref() == Some("rejected"));
    // Every change already approved: a merged pull request's version it approved (`approve_merged`), or an earlier
    // approval on the branch carried (`carried_approvals`). Approved as it stands.
    let approved = all.iter().filter(|s| is_change(s)).all(|s| s.review.as_deref() == Some("approved"));
    let review_state = match conclusion {
        "failed" => "none",
        _ if rejected => "rejected",
        _ if hold => "pending",
        "unchanged" => "auto_approved",
        "changes" if approved => "approved",
        _ if first_on_default => "auto_approved",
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
        let review_state =
            if build.review_state == "pending" { "auto_approved".to_string() } else { build.review_state.clone() };
        update!(build { stats, conclusion: Some("unchanged".to_string()), review_state }).await?;
    } else {
        update!(build { stats }).await?;
    }
    Ok(build)
}

/// Charge the organization for this build: every snapshot it sent (carried-forward snapshots weren't sent), the text
/// and image diffs it computed, the PDF pages it drew and the groups it checked. Charges only what wasn't charged
/// before (an early comparison charges as it goes), and records the total in `builds.charged`.
///
/// # Errors
/// On a database error.
pub async fn charge(build: &Build) -> laravel::Result<()> {
    // Its own short transaction under the build's advisory lock (a savepoint inside the conclusion's), so two charges
    // of one build (a run's, an early comparison's) never both charge the same delta.
    db::transaction(async |_| {
        lock(build.id).await?;
        charge_locked(build).await
    })
    .await
}

async fn charge_locked(build: &Build) -> laravel::Result<()> {
    let project = Project::find_or_fail(build.project_id).await?;
    let mut fresh = Build::find_or_fail(build.id).await?;
    let charged: Usage = serde_json::from_value(fresh.charged.clone()).unwrap_or_default();
    let id = build.id;
    let row = db::query!(
        "SELECT \
           (SELECT COUNT(*) FROM snapshots WHERE build_id = {id} AND NOT carried_forward AND state <> 'removed')::BIGINT AS checks, \
           (SELECT COUNT(*) FROM snapshots WHERE build_id = {id} AND NOT carried_forward AND kind = 'text' AND state = 'changed')::BIGINT AS text_diffs, \
           (SELECT COALESCE(SUM(jsonb_array_length(r.pages)), 0) FROM renders r \
             WHERE r.made_by_build_id = {id} AND NOT r.renderer_update)::BIGINT AS pages, \
           (SELECT COALESCE(SUM(jsonb_array_length(r.pages)), 0) FROM renders r \
             WHERE r.made_by_build_id = {id} AND r.renderer_update)::BIGINT AS renderer_update_pages, \
           (SELECT COUNT(DISTINCT d.id) FROM diffs d JOIN snapshot_pages p ON p.diff_id = d.id \
             JOIN snapshots s ON s.id = p.snapshot_id WHERE s.build_id = {id} AND d.made_by_build_id = {id})::BIGINT AS image_diffs"
    )
    .select_one()
    .await?;
    let get = |name: &str| -> i64 { row.as_ref().and_then(|r| r.try_get(name).ok()).unwrap_or(0) };
    let usage = Usage {
        snapshot_checks: get("checks"),
        text_diffs: get("text_diffs"),
        image_diffs: get("image_diffs"),
        rendered_pages: get("pages"),
        renderer_update_pages: get("renderer_update_pages"),
        groups_checked: groups::checks(&fresh).await?,
    };
    let delta = Usage {
        snapshot_checks: (usage.snapshot_checks - charged.snapshot_checks).max(0),
        text_diffs: (usage.text_diffs - charged.text_diffs).max(0),
        image_diffs: (usage.image_diffs - charged.image_diffs).max(0),
        rendered_pages: (usage.rendered_pages - charged.rendered_pages).max(0),
        renderer_update_pages: (usage.renderer_update_pages - charged.renderer_update_pages).max(0),
        groups_checked: (usage.groups_checked - charged.groups_checked).max(0),
    };
    let amount = delta.credits();
    // Pages redrawn for a renderer update cost nothing, but the credit history still lists them (a 0-credit line when
    // they come alone).
    if amount > 0 || delta.renderer_update_pages > 0 {
        let reference = format!("build {}/{}: {}", project.slug, build.number, delta.describe());
        credits::spend(
            project.organization_id,
            amount,
            "build",
            Some(&reference),
            Some(Spender::of(&project)),
            Some(build.id),
        )
        .await?;
    }
    let total = Usage {
        snapshot_checks: usage.snapshot_checks.max(charged.snapshot_checks),
        text_diffs: usage.text_diffs.max(charged.text_diffs),
        image_diffs: usage.image_diffs.max(charged.image_diffs),
        rendered_pages: usage.rendered_pages.max(charged.rendered_pages),
        renderer_update_pages: usage.renderer_update_pages.max(charged.renderer_update_pages),
        groups_checked: usage.groups_checked.max(charged.groups_checked),
    };
    let charged = serde_json::to_value(total).unwrap_or_default();
    update!(fresh { charged }).await?;
    Ok(())
}

/// [`stop_if_out_of_credits`] for a request (finalizing a build through the API or MCP): it fails the build at once
/// only when no automatic pack could help. When one could, the build stays processing and its job, which runs this
/// check again before comparing anything, buys the pack: a request never waits on Stripe's calls (sc-9146).
///
/// # Errors
/// On a database error.
pub async fn stop_if_out_of_credits_without_reloading(build: Build) -> laravel::Result<Build> {
    if build.state != "processing" {
        return Ok(build);
    }
    let project = Project::find_or_fail(build.project_id).await?;
    let org = Organization::find_or_fail(project.organization_id).await?;
    if credits::out_of_credits_for(&org, Spender::of(&project)).await?
        && crate::billing::reload::may_reload(&org).await?
    {
        return Ok(build);
    }
    stop_if_out_of_credits(build).await
}

/// Fail a build that's processing when its organization is out of credits, after billing's chance to reload (the
/// `CreditsRanOut` event's listeners run first). Billing's listeners hear `BuildStoppedForCredits` (the monthly email).
///
/// # Errors
/// On a database error.
pub async fn stop_if_out_of_credits(mut build: Build) -> laravel::Result<Build> {
    if build.state != "processing" {
        return Ok(build);
    }
    let project = Project::find_or_fail(build.project_id).await?;
    let spender = Spender::of(&project);
    let org = Organization::find_or_fail(project.organization_id).await?;
    if !credits::out_of_credits_for(&org, spender).await? {
        return Ok(build);
    }
    CreditsRanOut { organization_id: org.id }.dispatch().await?;
    let org = Organization::find_or_fail(org.id).await?;
    if !credits::out_of_credits_for(&org, spender).await? {
        return Ok(build);
    }
    let plan = crate::billing::plan_by_id(&org.plan);
    let what_now = if plan.credit_packs {
        "Buy a credit pack on the billing page, or raise the limit on automatic reloads."
    } else {
        "Upgrade to Team on the billing page, or wait for the allowance to renew on the 1st."
    };
    let error = Some(format!(
        "{} has used this month's {} credits on the {} plan and has no pack credits left, so this build wasn't \
         compared. {what_now}",
        org.name,
        credits::thousands(super::credit_overrides::allowance_of(org.id, &org.plan).await?),
        plan.name
    ));
    update!(build { state: "failed", error_code: Some(OUT_OF_CREDITS.to_string()), error }).await?;
    BuildStoppedForCredits { build_id: build.id, organization_id: org.id }.dispatch().await?;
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

/// How long a local build may wait for its next upload before it's finished as a subset ([`LOCAL_FINISHED`]). CI
/// builds wait their project's `receive_timeout_minutes` instead ([`expire_abandoned`]).
pub const LOCAL_FINISH_AFTER_MINUTES: i32 = 60;

/// `error_code` of a CI build that timed out: nothing arrived for its project's `receive_timeout_minutes`, so it was
/// closed ([`timed_out_error`]). Its check completes as `timed_out`, and people and agents see "Timed out".
pub const TIMED_OUT: &str = "timed_out";

/// The error a timed-out build carries, with its project's timeout. Its first clause, up to ", so ", is the check's
/// title: "Timed out: no uploads for 60 minutes".
#[must_use]
pub fn timed_out_error(minutes: i32) -> String {
    format!(
        "Timed out: no uploads for {minutes} minutes, so VisualCI closed this build: the CI job most likely stopped \
         before `visualci build finalize`. Re-run the job to send a new build."
    )
}

/// `error_code` of a build its CI job closed itself, saying it failed (`POST /api/v1/builds/{id}/abort`, [`abort`]).
pub const ABORTED: &str = "aborted";

/// The longest message an aborted build keeps from its CI job, in characters.
pub const ABORT_MESSAGE_MAX: usize = 1000;

/// The error an aborted build carries: the CI job's message, trimmed and cut to [`ABORT_MESSAGE_MAX`] characters, or
/// a general one without it.
#[must_use]
pub fn aborted_error(message: Option<&str>) -> String {
    let message = message.map(str::trim).filter(|m| !m.is_empty());
    let why = message.map_or_else(
        || "the CI job stopped before `visualci build finalize`".to_string(),
        |m| m.chars().take(ABORT_MESSAGE_MAX).collect(),
    );
    format!("The CI job sending this build failed, so VisualCI closed it: {why}")
}

/// Close a build its CI job gave up on (an upload refused, a crash before `visualci build finalize`): one still
/// receiving fails at once with [`ABORTED`] and [`aborted_error`], and its check and pages follow (`BuildChanged`),
/// as [`expire_abandoned`]'s do. Its queued renders stay, as theirs do: a later empty rerun may finalize the build
/// and compare it (`reruns::unfinished`). A build already processing, completed or failed is left as it is, so the
/// CLI may call this more than once. Returns the build as it is now.
///
/// # Errors
/// On a database or queue error.
pub async fn abort(build_id: i64, message: Option<&str>) -> laravel::Result<Build> {
    let error = aborted_error(message);
    let closed: Option<i64> = db::query!(
        "UPDATE builds SET state = 'failed', conclusion = 'failed', review_state = 'none', error = {error}, \
           error_code = {ABORTED}, completed_at = now(), updated_at = now() \
         WHERE id = {build_id} AND state = 'receiving' RETURNING id"
    )
    .scalar()
    .await?;
    if closed.is_some() {
        crate::events::BuildChanged { build_id }.dispatch().await?;
    }
    Build::find_or_fail(build_id).await
}

/// A receiving build's CI job is still working on it (`POST /api/v1/builds/{id}/alive`): its timeout counts from now.
/// A build in any other state is left as it is. Returns the build as it is now.
///
/// # Errors
/// On a database error.
pub async fn keep_alive(build_id: i64) -> laravel::Result<Build> {
    db::query!("UPDATE builds SET updated_at = now() WHERE id = {build_id} AND state = 'receiving'").update().await?;
    Build::find_or_fail(build_id).await
}

/// Builds nothing arrived for in their time (in one project, or everywhere): CI builds time out after their project's
/// `receive_timeout_minutes`, failing with [`TIMED_OUT`] and [`timed_out_error`]; local runs (which often end without
/// finalizing) are finished as subsets after [`LOCAL_FINISH_AFTER_MINUTES`] and processed. Their checks and pages
/// follow (`BuildChanged`). Returns how many it expired.
///
/// # Errors
/// On a database or queue error.
pub async fn expire_abandoned(project_id: Option<i64>) -> laravel::Result<usize> {
    let ids =
        |rows: Vec<laravel::db::AnyRow>| -> Vec<i64> { rows.iter().filter_map(|r| r.try_get("id").ok()).collect() };
    // CI builds quiet for longer than their project's timeout. A build's last arrival counts its bundles too: a big
    // bundle can take minutes to send.
    let quiet = db::query!(
        "SELECT b.id, p.receive_timeout_minutes AS minutes FROM builds b JOIN projects p ON p.id = b.project_id \
         WHERE b.mode <> 'local' AND b.state = 'receiving' \
           AND ({project_id}::BIGINT IS NULL OR b.project_id = {project_id}) \
           AND GREATEST(b.updated_at, \
             COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at), \
             COALESCE((SELECT MAX(u.updated_at) FROM bundle_uploads u WHERE u.build_id = b.id), b.created_at)) \
             < now() - make_interval(mins => p.receive_timeout_minutes) \
         ORDER BY b.id"
    )
    .select()
    .await?;
    let mut failed = Vec::new();
    for row in &quiet {
        let (id, minutes): (i64, i32) = (row.try_get("id")?, row.try_get("minutes")?);
        let error = timed_out_error(minutes);
        // Still receiving and still quiet: an upload or a finalize that came meanwhile keeps it.
        let closed: Option<i64> = db::query!(
            "UPDATE builds b SET state = 'failed', conclusion = 'failed', review_state = 'none', error = {error}, \
               error_code = {TIMED_OUT}, completed_at = now(), updated_at = now() \
             WHERE b.id = {id} AND b.state = 'receiving' \
               AND GREATEST(b.updated_at, \
                 COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at), \
                 COALESCE((SELECT MAX(u.updated_at) FROM bundle_uploads u WHERE u.build_id = b.id), b.created_at)) \
                 < now() - make_interval(mins => {minutes}) \
             RETURNING b.id"
        )
        .scalar()
        .await?;
        failed.extend(closed);
    }
    let minutes = LOCAL_FINISH_AFTER_MINUTES;
    let finished = ids(db::query!(
        "UPDATE builds b SET state = 'processing', subset = true, allow_empty = true, \
           warnings = b.warnings || jsonb_build_array({LOCAL_FINISHED}::TEXT), finalized_at = now(), updated_at = now() \
         WHERE b.mode = 'local' AND b.state = 'receiving' AND ({project_id}::BIGINT IS NULL OR b.project_id = {project_id}) \
           AND GREATEST(b.updated_at, \
             COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at)) \
             < now() - make_interval(mins => {minutes}) \
         RETURNING b.id"
    )
    .select()
    .await?);
    for id in &failed {
        crate::events::BuildChanged { build_id: *id }.dispatch().await?;
    }
    for id in &finished {
        let build = stop_if_out_of_credits(Build::find_or_fail(*id).await?).await?;
        if build.state == "processing" {
            crate::jobs::process_build::ProcessBuild { build_id: *id }.dispatch().await?;
        } else {
            crate::events::BuildChanged { build_id: *id }.dispatch().await?;
        }
    }
    Ok(failed.len() + finished.len())
}

/// The error a build carries when the GitHub Actions run sending it ended without finalizing it. Its first clause,
/// up to ", so ", is the check's title.
#[must_use]
pub fn run_ended_error(conclusion: &str, run_url: &str) -> String {
    let how = match conclusion {
        "cancelled" => "was cancelled",
        "timed_out" => "timed out",
        _ => "failed",
    };
    format!(
        "The CI run sending this build {how}, so VisualCI closed it before `visualci build finalize`: {run_url}. \
         Re-run the job to send a new build."
    )
}

/// Close the builds a GitHub Actions run was still sending when it ended without succeeding: CI builds of these
/// projects for `head_sha` that are still receiving and whose job link is that run (another workflow failing on the
/// same commit leaves them alone). They fail with [`run_ended_error`], as the sweep's abandoned builds do, and their
/// checks and pages follow. Returns how many it closed; safe to run twice.
///
/// # Errors
/// On a database or queue error.
pub async fn close_for_ended_run(
    project_ids: &[i64],
    head_sha: &str,
    run_url: &str,
    conclusion: &str,
) -> laravel::Result<usize> {
    let error = run_ended_error(conclusion, run_url);
    let (sha, url) = (head_sha.to_string(), run_url.trim_end_matches('/').to_lowercase());
    let mut ids = Vec::new();
    for &project_id in project_ids {
        let rows = db::query!(
            "UPDATE builds b SET state = 'failed', conclusion = 'failed', review_state = 'none', error = {error}, \
               completed_at = now(), updated_at = now() \
             WHERE b.project_id = {project_id} AND b.commit_sha = {sha} AND b.mode <> 'local' \
               AND b.state = 'receiving' AND rtrim(lower(b.environment_info->>'job_url'), '/') = {url} \
             RETURNING b.id"
        )
        .select()
        .await?;
        ids.extend(rows.iter().filter_map(|r| r.try_get::<i64>("id").ok()));
    }
    for id in &ids {
        crate::events::BuildChanged { build_id: *id }.dispatch().await?;
    }
    Ok(ids.len())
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
        if credits::out_of_credits_for(&org, Spender::of(&project)).await? {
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
    fill_image_fingerprints(&mut snapshots, &missing, store, WEB_FINGERPRINT_CONCURRENCY).await?;
    let (resolved, _) = baselines::resolve(build, &project).await?;
    let mut out = Vec::with_capacity(snapshots.len());
    for mut snapshot in snapshots {
        if snapshot.source_blob.as_ref().is_some_and(|b| missing.contains(b)) {
            out.push(snapshot);
            continue;
        }
        if snapshot.kind == "document" {
            if snapshot.render_id.is_none() {
                let key = settings.renderer_key(snapshot.engine.as_deref(), renderer_version);
                let render = queue_render(project.id, &key, &mut snapshot).await?;
                let render_id = Some(render.id);
                update!(snapshot { render_id }).await?;
            }
            let render = Render::find_or_fail(snapshot.render_id.unwrap_or_default()).await?;
            match render.state.as_str() {
                "done" => fill_document_fingerprint(&mut snapshot).await?,
                "failed" => {
                    let error = format!("rendering failed: {}", render.error.unwrap_or_default());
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
            Ok(()) => set_baseline_id(&mut snapshot, row).await?,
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

/// The warning on a local build nobody reviewed for [`LOCAL_IDLE_DAYS`].
pub const LOCAL_IDLE: &str = "Closed without review: a local build, idle for 7 days.";
/// How long a local build waits for its own person's review before it leaves the waiting lists.
pub const LOCAL_IDLE_DAYS: i32 = 7;
/// A build still processing this long after its last change, with no run holding it, is run again: its job's dispatch
/// was lost, or its run's worker was killed (a deploy) and the job's next attempt found the dead run's hold still there
/// and left it a note it never read (4 Dec 2026, build 1069). A live run renews its hold, so it's never run twice.
pub const RESTART_AFTER_MINUTES: i32 = 3;
/// A build still processing this long after it was finalized fails: something keeps it from finishing.
pub const GIVE_UP_AFTER_HOURS: i32 = 6;
/// The error on a build that never finished processing.
pub const STUCK: &str = "This build didn't finish comparing within 6 hours, so VisualCI stopped it. Re-run the CI job \
to send it again; if it happens again, tell us with `support_send`.";

/// What a sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub expired: usize,
    pub idle_local_closed: usize,
    pub restarted: usize,
    pub stuck_failed: usize,
}

/// The sweep the scheduler runs every few minutes: expire abandoned builds ([`expire_abandoned`]), close local builds
/// idle for a week, run again builds processing with no change for [`RESTART_AFTER_MINUTES`] (a lost dispatch, a
/// crashed worker), and fail builds still processing [`GIVE_UP_AFTER_HOURS`] after they were finalized.
///
/// # Errors
/// On a database or queue error.
pub async fn sweep() -> laravel::Result<Swept> {
    let expired = expire_abandoned(None).await?;
    let days = LOCAL_IDLE_DAYS;
    let idle: Vec<i64> = db::query!(
        "UPDATE builds b SET review_state = 'closed', warnings = b.warnings || jsonb_build_array({LOCAL_IDLE}::TEXT), \
           updated_at = now() \
         WHERE b.mode = 'local' AND b.review_state = 'pending' \
           AND GREATEST(b.updated_at, \
             COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at)) \
             < now() - make_interval(days => {days}) \
         RETURNING b.id"
    )
    .select_as()
    .await?;
    let hours = GIVE_UP_AFTER_HOURS;
    let stuck: Vec<i64> = db::query!(
        "UPDATE builds SET state = 'failed', conclusion = 'failed', review_state = 'none', error = {STUCK}, \
           completed_at = now(), updated_at = now() \
         WHERE state = 'processing' AND COALESCE(finalized_at, created_at) < now() - make_interval(hours => {hours}) \
         RETURNING id"
    )
    .select_as()
    .await?;
    let minutes = RESTART_AFTER_MINUTES;
    let restart: Vec<i64> = db::query!(
        "SELECT id FROM builds WHERE state = 'processing' AND updated_at < now() - make_interval(mins => {minutes}) \
         ORDER BY id"
    )
    .select_as()
    .await?;
    for id in idle.iter().chain(&stuck) {
        crate::events::BuildChanged { build_id: *id }.dispatch().await?;
    }
    let mut restarted = 0;
    for id in restart {
        if processing_lock(id)?.is_locked().await? {
            continue;
        }
        crate::jobs::process_build::ProcessBuild { build_id: id }.dispatch().await?;
        restarted += 1;
    }
    Ok(Swept { expired, idle_local_closed: idle.len(), restarted, stuck_failed: stuck.len() })
}
