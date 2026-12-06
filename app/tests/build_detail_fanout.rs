//! A group sourced by many builds must not make any build's page heavier (sc-10076).
//!
//! `effective_snapshots` repeats a held row's `id` once for every build that sources its group, so a query that joins
//! the view on `id` fans out: a project whose suite carried a group forward through a few thousand builds turned one
//! build page's few hundred rows into two million, and web ran out of memory. The rows a page reads that way don't show
//! in its answer (a set, a count), so this test measures what the page allocates instead: the same build, its group
//! sourced by eight builds and by two hundred, must cost about the same.
//!
//! In a test binary of its own: the counting allocator sees the whole process, and other tests running beside it would
//! count too.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use app::models::{Build, Snapshot, User};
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

/// Snapshots in each group.
const SNAPSHOTS: usize = 40;

async fn build(project_id: i64, number: i32, base: Option<i64>) -> laravel::Result<Build> {
    create!(Build {
        pid: laravel::str::uuid7(),
        project_id: project_id,
        number: number,
        commit_sha: format!("c{number}"),
        branch: "main",
        base_build_id: base,
        state: "completed",
    })
    .await
}

async fn snapshot(build_id: i64, group: &str, name: &str, state: &str, base: Option<i64>) -> laravel::Result<Snapshot> {
    create!(Snapshot {
        pid: laravel::str::uuid7(),
        build_id: build_id,
        group_key: group,
        name: name,
        kind: "image",
        source_fingerprint: format!("fp-{name}-{state}"),
        state: state,
        base_snapshot_id: base,
    })
    .await
}

async fn source(build_id: i64, group: &str, holder: i64) -> laravel::Result<()> {
    let count = i32::try_from(SNAPSHOTS).unwrap_or(i32::MAX);
    db::query!(
        "INSERT INTO build_groups (build_id, key, hash, snapshot_count, source_build_id) \
         VALUES ({build_id}, {group}, 'h', {count}, {holder})"
    )
    .insert()
    .await?;
    Ok(())
}

/// A project whose first build holds groups `a` and `c`, then `sourcing` builds that each read both from it, then the
/// build looked at. It reads `a` too, and its own rows changed against the held ones (`base_snapshot_id`, the rows a
/// page looks up by id): group `c`, each row against the held row of the same name, as a real change is; and group
/// `b`, against `a`'s rows. Returns the looked-at build's number.
async fn project_with(org: &app::models::Organization, slug: &str, sourcing: i32) -> laravel::Result<i32> {
    let project = fixtures::project(org, slug).await?;
    let holder = build(project.id, 1, None).await?;
    let (mut held_a, mut held_c) = (Vec::new(), Vec::new());
    for n in 0..SNAPSHOTS {
        held_a.push(snapshot(holder.id, "a", &format!("a/{n}.png"), "added", None).await?);
        held_c.push(snapshot(holder.id, "c", &format!("c/{n}.png"), "added", None).await?);
    }
    let mut base = holder.id;
    for number in 2..=sourcing + 1 {
        let b = build(project.id, number, Some(base)).await?;
        source(b.id, "a", holder.id).await?;
        source(b.id, "c", holder.id).await?;
        base = b.id;
    }
    let number = sourcing + 2;
    let looked_at = build(project.id, number, Some(base)).await?;
    source(looked_at.id, "a", holder.id).await?;
    for (n, (a, c)) in held_a.iter().zip(&held_c).enumerate() {
        snapshot(looked_at.id, "b", &format!("b/{n}.png"), "changed", Some(a.id)).await?;
        snapshot(looked_at.id, "c", &format!("c/{n}.png"), "changed", Some(c.id)).await?;
    }
    Ok(number)
}

#[laravel::test]
async fn a_group_sourced_by_many_builds_costs_a_build_page_and_get_build_nothing_more(
    app: Application,
) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let email = format!("ada-{}@example.com", laravel::str::uuid7().simple());
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: email, staff: false }).await?;
    fixtures::member(&org, &ada, "admin").await?;
    // A few sourcing builds against two hundred: eight or more, so the branch has the history the page's hints read
    // (flaky_in's window) on both sides, and both run the same code.
    let few = project_with(&org, "few", 8).await?;
    let fanned = project_with(&org, "fanned", 200).await?;
    // The view really does repeat the held rows: 202 copies of each in the fanned project.
    let copies: Option<i64> = db::query!(
        "SELECT count(*) FROM effective_snapshots e JOIN builds b ON b.id = e.build_id \
         JOIN projects p ON p.id = b.project_id WHERE p.slug = 'fanned' AND e.name = 'a/0.png'"
    )
    .scalar()
    .await?;
    assert_eq!(copies, Some(202), "the fixture fans out");

    // Every measurement is taken before any is judged, so a failure names every path that grew.
    let mut grew = Vec::new();
    let page = |slug: &str, number: i32| format!("/api/ui/orgs/acme/projects/{slug}/builds/{number}");
    // Once each first, so one-time costs (caches, the first connection) don't count against either.
    for (slug, number) in [("few", few), ("fanned", fanned), ("few", 1), ("fanned", 1)] {
        app.get(page(slug, number)).acting_as(&ada).await.assert_ok();
    }
    for number in [(few, fanned), (1, 1)] {
        let (small, small_peak) = peak_during(app.get(page("few", number.0)).acting_as(&ada)).await;
        let (big, big_peak) = peak_during(app.get(page("fanned", number.1)).acting_as(&ada)).await;
        small.assert_ok();
        big.assert_ok();
        let (small, big) = (small.json().clone(), big.json().clone());
        assert_eq!(small["snapshots"].as_array().map(Vec::len), big["snapshots"].as_array().map(Vec::len));
        let line =
            format!("build page of #{}: {small_peak} bytes with 8 sourcing builds, {big_peak} with 200", number.0);
        eprintln!("{line}");
        if big_peak > small_peak * 3 / 2 + (1 << 20) {
            grew.push(line);
        }
    }

    // MCP's get_build, the path that took production down: the same comparison, through a personal token.
    let token = format!("vcu_{}", laravel::str::uuid7().simple());
    let (hash, short, user_id) = (app::models::token_hash(&token), token[..6].to_string(), ada.id);
    db::query!(
        "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({user_id}, 'agent', {hash}, {short}, now(), now())"
    )
    .insert()
    .await?;
    let get_build = |slug: &str, number: i32| {
        let call = serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "get_build", "arguments": {
                "project": format!("acme/{slug}"), "build": number, "include_unchanged": true,
            } },
        });
        app.post("/mcp")
            .header("authorization", format!("Bearer {token}"))
            .json(call)
            .header("accept", "application/json, text/event-stream")
    };
    for (slug, number) in [("few", few), ("fanned", fanned), ("few", 1), ("fanned", 1)] {
        get_build(slug, number).await.assert_ok();
    }
    for number in [(few, fanned), (1, 1)] {
        let (small, small_peak) = peak_during(get_build("few", number.0)).await;
        let (big, big_peak) = peak_during(get_build("fanned", number.1)).await;
        let (small, big) = (small.json().clone(), big.json().clone());
        for answer in [&small, &big] {
            assert_eq!(answer["result"]["isError"].as_bool(), Some(false), "{answer}");
        }
        let count = |a: &serde_json::Value| a["result"]["structuredContent"]["snapshots"].as_array().map(Vec::len);
        assert_eq!(count(&small), count(&big));
        let line =
            format!("get_build of #{}: {small_peak} bytes with 8 sourcing builds, {big_peak} with 200", number.0);
        eprintln!("{line}");
        if big_peak > small_peak * 3 / 2 + (1 << 20) {
            grew.push(line);
        }
    }
    assert!(grew.is_empty(), "more builds sourcing the group made these read more:\n{}", grew.join("\n"));
    Ok(())
}
