//! The build page's read of only the snapshots that changed since its last one (sc-10101).
//!
//! While a build processes, an open build page reads it again on every change. A full read of a large build loads
//! every snapshot, page count and thumbnail check each time; with `?since=` (the last read's `read_at`) it reads only
//! the rows that changed. This test measures what each allocates on a build of 2,000 snapshots of which 10 change,
//! and checks that the partial read says what the page needs to merge it (the rows, how many the build has).
//!
//! In a test binary of its own: the counting allocator sees the whole process, and other tests running beside it would
//! count too.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{Build, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: passes every call through to the system allocator, only counting the bytes.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed through.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let now = NOW.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract, passed through.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The most memory in use while `work` runs, above what was in use when it started.
async fn peak_during<T>(work: impl IntoFuture<Output = T>) -> (T, usize) {
    let work = work.into_future();
    let start = NOW.load(Ordering::Relaxed);
    PEAK.store(start, Ordering::Relaxed);
    let out = work.await;
    (out, PEAK.load(Ordering::Relaxed).saturating_sub(start))
}

const SNAPSHOTS: i32 = 2_000;
const CHANGING: i64 = 10;

/// A processing build of [`SNAPSHOTS`] changed snapshots of one changed page each, last written an hour ago.
async fn large_build(project_id: i64) -> laravel::Result<Build> {
    let build = create!(Build {
        pid: laravel::str::uuid7(),
        project_id: project_id,
        number: 1,
        commit_sha: "c1",
        branch: "main",
        state: "processing",
    })
    .await?;
    let build_id = build.id;
    db::query!(
        "INSERT INTO snapshots (pid, build_id, name, kind, source_fingerprint, state, updated_at) \
         SELECT gen_random_uuid(), {build_id}, 'page-' || lpad(n::text, 4, '0') || '.png', 'image', 'fp-' || n, \
           'changed', now() - interval '1 hour' FROM generate_series(1, {SNAPSHOTS}) n"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO snapshot_pages (snapshot_id, position, op, state, head_index, base_index, head_image, base_image) \
         SELECT id, 0, 'changed', 'changed', 0, 0, md5('head' || id), md5('base' || id) FROM snapshots \
         WHERE build_id = {build_id}"
    )
    .insert()
    .await?;
    Ok(build)
}

#[laravel::test]
async fn a_read_since_the_last_one_reads_only_the_changed_snapshots(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let email = format!("ada-{}@example.com", laravel::str::uuid7().simple());
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: email, staff: false }).await?;
    fixtures::member(&org, &ada, "admin").await?;
    let project = fixtures::project(&org, "web").await?;
    let build = large_build(project.id).await?;
    let page = "/api/ui/orgs/acme/projects/web/builds/1";
    // Once first, so one-time costs (caches, the first connection) count against neither.
    app.get(page).acting_as(&ada).await.assert_ok();

    let (full, full_peak) = peak_during(app.get(page).acting_as(&ada)).await;
    full.assert_ok();
    let full = full.json().clone();
    assert_eq!(full["snapshots"].as_array().map(Vec::len), Some(2_000));
    assert!(full.get("partial").is_none(), "a read without since is whole: {}", full["partial"]);
    let read_at = full["read_at"].as_str().expect("every read says when it began").to_string();

    // Ten snapshots finish comparing: their state, and their row's updated_at.
    let build_id = build.id;
    db::query!(
        "UPDATE snapshots SET state = 'unchanged', updated_at = now() WHERE id IN \
           (SELECT id FROM snapshots WHERE build_id = {build_id} ORDER BY name LIMIT {CHANGING})"
    )
    .update()
    .await?;

    let since = format!("{page}?since={}", urlencoding(&read_at));
    let (partial, partial_peak) = peak_during(app.get(&since).acting_as(&ada)).await;
    partial.assert_ok();
    let partial = partial.json().clone();
    eprintln!("build page of 2,000 snapshots: {full_peak} bytes read whole, {partial_peak} since the last read");
    assert_eq!(partial["partial"], true);
    assert_eq!(partial["count"], 2_000);
    let rows = partial["snapshots"].as_array().expect("snapshots");
    assert_eq!(rows.len(), 10, "only the changed rows");
    assert!(rows.iter().all(|r| r["state"] == "unchanged" && r["changed_pages"] == 1), "{rows:?}");
    assert!(partial["build"]["state"] == "processing" && partial["read_at"].is_string());
    assert!(
        partial_peak * 10 < full_peak,
        "a read of 10 changed snapshots allocated {partial_peak} bytes, a whole read {full_peak}"
    );

    // A group read from another build since then brings rows with older updated_at: the page reads it whole.
    db::query!(
        "INSERT INTO build_groups (build_id, key, hash, snapshot_count, source_build_id) \
         VALUES ({build_id}, 'g', 'h', 0, {build_id})"
    )
    .insert()
    .await?;
    let regrouped = app.get(&since).acting_as(&ada).await;
    regrouped.assert_ok();
    assert!(regrouped.json().get("partial").is_none(), "a new group makes the read whole");
    // So does a `since` the server can't read.
    let odd = app.get(format!("{page}?since=yesterday")).acting_as(&ada).await;
    odd.assert_ok();
    assert_eq!(odd.json()["snapshots"].as_array().map(Vec::len), Some(2_000));
    // And a build that's done, which concluding may have moved into groups read from earlier builds.
    db::query!("DELETE FROM build_groups WHERE build_id = {build_id}").delete().await?;
    let still = app.get(&since).acting_as(&ada).await;
    assert_eq!(still.json()["partial"], true, "processing, no new group: partial again");
    db::query!("UPDATE builds SET state = 'completed' WHERE id = {build_id}").update().await?;
    let done = app.get(&since).acting_as(&ada).await;
    done.assert_ok();
    assert!(done.json().get("partial").is_none(), "a finished build is read whole");
    assert_eq!(done.json()["snapshots"].as_array().map(Vec::len), Some(2_000));
    Ok(())
}

/// `read_at` for a query string: its `+` would read as a space.
fn urlencoding(s: &str) -> String {
    s.replace('+', "%2B").replace(':', "%3A")
}
