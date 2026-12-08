//! Derived snapshots (`derived` in visualci.yml, `visualci_core::derived`): pictures of other snapshots, such as a
//! landing page showing the app's screens. A derived snapshot's change settles, approved by VisualCI, when:
//! - every changed pixel lies inside the rectangles the uploader says it draws its sources in (`meta.derived_rects`),
//!   checked while the build compares ([`mark`], which reads images);
//! - at least one of its sources in the build changed;
//! - and every source is approved or unchanged, none failed.
//!
//! [`apply`] settles them when the build concludes, and again after every review, which may approve the last source
//! or reject one (a settled snapshot then waits again). With no rectangles it's an ordinary change; with a change
//! outside them it says so, and waits for a person. A settled snapshot is approved with a `derived` baseline and
//! names its sources in `meta.derived_sources`.

use std::collections::HashMap;

use laravel::db;
use visualci_core::derived::{Compiled, outside, rects};

use super::matching::{Images, page_changes, unchanged_in};
use super::snapshots::{is_change, is_config_item};
use crate::models::{Build, Snapshot};
use crate::storage::BlobStore;

/// Set while comparing: `inside` when every changed pixel lies inside the rectangles, `outside` when one doesn't.
pub const CHECK: &str = "derived_check";
/// A settled snapshot's changed sources, by name.
pub const SOURCES: &str = "derived_sources";
/// `visualci_core::diff` keeps a page's 200 largest regions: a list that long may be missing some.
const MAX_REGIONS: usize = 200;

/// A file's `derived` rules as (pictures, source) glob pairs: settings with a pair their base's didn't have may settle
/// a change the base's wouldn't (`BuildSettings::hides_more_than`).
#[must_use]
pub fn pairs(config: Option<&visualci_core::config::Config>) -> std::collections::HashSet<(String, String)> {
    let rules = config.map(|c| c.derived.as_slice()).unwrap_or_default();
    rules.iter().flat_map(|d| d.from.all().iter().map(|f| (d.snapshots.clone(), f.clone()))).collect()
}

fn rules(build: &Build) -> Vec<Compiled> {
    super::build_settings::stored_config(build)
        .ok()
        .flatten()
        .map(|c| c.derived.iter().map(Compiled::new).collect())
        .unwrap_or_default()
}

/// Mark each changed derived snapshot with whether its change lies inside its rectangles ([`CHECK`]). Returns how many
/// lie inside.
///
/// # Errors
/// On a database or blob store error.
pub async fn mark(store: &BlobStore, build: &Build) -> laravel::Result<usize> {
    // Only this run's word counts: an uploader's `meta` never says so itself
    let id = build.id;
    db::query!(
        "UPDATE snapshots SET meta = meta - {CHECK}::TEXT WHERE build_id = {id} AND jsonb_exists(meta, {CHECK}::TEXT)"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE snapshots SET meta = meta - {SOURCES}::TEXT WHERE build_id = {id} AND review IS NULL \
           AND jsonb_exists(meta, {SOURCES}::TEXT)"
    )
    .update()
    .await?;
    let rules = rules(build);
    if rules.is_empty() {
        return Ok(0);
    }
    let changed: Vec<Snapshot> = Snapshot::query()
        .filter(Snapshot::build_id.eq(id) & Snapshot::state.eq("changed") & Snapshot::kind.ne("text"))
        .get()
        .await?;
    let mut images = Images::new(store);
    let mut inside = 0;
    for s in changed.iter().filter(|s| !s.sourced && !is_config_item(s) && rules.iter().any(|r| r.is_derived(&s.name)))
    {
        let Some(rects) = rects(&s.meta) else { continue };
        images.clear();
        // Every changed page has its diff read here, or nothing is vouched for
        let pages = page_changes(s.id).await?;
        let sid = s.id;
        let changed_pages: i64 =
            db::query!("SELECT COUNT(*) FROM snapshot_pages WHERE snapshot_id = {sid} AND state = 'changed'")
                .scalar()
                .await?
                .unwrap_or(0);
        let mut within = super::composition::pages_match(s.id).await?
            && i64::try_from(pages.len()).is_ok_and(|n| n == changed_pages);
        for page in pages {
            if !within || unprovable(page.size_changed, page.regions.len(), page.changed_pixels) {
                within = false;
                break;
            }
            let out: Vec<_> = page.regions.iter().flat_map(|r| outside(*r, &rects)).collect();
            within = out.is_empty() || unchanged_in(&mut images, &page, &out).await;
        }
        let (sid, check) = (s.id, if within { "inside" } else { "outside" });
        db::query!(
            "UPDATE snapshots SET meta = meta || jsonb_build_object({CHECK}::TEXT, {check}::TEXT) WHERE id = {sid}"
        )
        .update()
        .await?;
        inside += usize::from(within);
    }
    Ok(inside)
}

/// Whether a changed page's regions can't vouch for where it changed: it changed size (its regions say nothing about
/// the rest of it), its list of regions may have been cut short (the diff keeps the 200 largest), or it has changed
/// pixels and no region to test.
fn unprovable(size_changed: bool, regions: usize, changed_pixels: u64) -> bool {
    size_changed || regions >= MAX_REGIONS || (changed_pixels > 0 && regions == 0)
}

/// A rule's sources in the build: their changes, and whether any failed.
struct Sources<'a> {
    changes: Vec<&'a Snapshot>,
    failed: usize,
}

impl Sources<'_> {
    fn waiting(&self) -> usize {
        self.failed + self.changes.iter().filter(|s| s.review.as_deref() != Some("approved")).count()
    }

    fn settle(&self) -> bool {
        !self.changes.is_empty() && self.waiting() == 0
    }
}

/// Each derived snapshot of the build with its rule's sources.
fn derived_of<'a>(rules: &[Compiled], all: &'a [Snapshot]) -> Vec<(&'a Snapshot, Sources<'a>)> {
    let mut out = Vec::new();
    for s in all.iter().filter(|s| s.state == "changed" && !s.sourced && !is_config_item(s)) {
        let Some(rule) = rules.iter().find(|r| r.is_derived(&s.name)) else { continue };
        let sources: Vec<&Snapshot> = all.iter().filter(|o| !is_config_item(o) && rule.is_source(&o.name)).collect();
        let failed = sources.iter().filter(|o| o.state == "failed").count();
        out.push((s, Sources { changes: sources.into_iter().filter(|o| is_change(o)).collect(), failed }));
    }
    out
}

/// Settle the derived snapshots whose sources are all approved now, and unsettle those whose no longer are. Returns
/// how many it settled. The caller works out the build's review state afterwards.
///
/// # Errors
/// On a database error.
pub async fn apply(build: &Build) -> laravel::Result<usize> {
    let rules = rules(build);
    if rules.is_empty() {
        return Ok(0);
    }
    let all = super::snapshots::of_build(build.id).await?;
    let mut settled = 0;
    for (s, sources) in derived_of(&rules, &all) {
        let sid = s.id;
        let ours = s.meta.get(SOURCES).is_some();
        if s.review.is_none() && s.meta.get(CHECK).and_then(|v| v.as_str()) == Some("inside") && sources.settle() {
            let key = [(s.name.clone(), s.platform.clone())];
            if !super::comments::open_on(build.project_id, &build.branch, &key).await?.is_empty() {
                continue;
            }
            let names: Vec<&str> = sources.changes.iter().map(|o| o.name.as_str()).collect();
            let names = serde_json::json!(names);
            db::query!(
                "UPDATE snapshots SET review = 'approved', meta = meta || jsonb_build_object({SOURCES}::TEXT, \
                   {names}::JSONB), updated_at = now() WHERE id = {sid}"
            )
            .update()
            .await?;
            super::baselines::record(build, &[s], None, None, "derived").await?;
            settled += 1;
        } else if ours && s.review.as_deref() == Some("approved") && !sources.settle() {
            db::query!(
                "UPDATE snapshots SET review = NULL, meta = meta - {SOURCES}::TEXT, updated_at = now() WHERE id = {sid}"
            )
            .update()
            .await?;
            super::baselines::withdraw(build, &[s]).await?;
        }
    }
    Ok(settled)
}

/// Why a derived snapshot settled or waits, for the build page, `get_build` and the snapshot page.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Hint {
    /// `settled`, `waiting` (on its sources) or `outside` (changed outside the screens it shows).
    pub state: &'static str,
    pub label: String,
}

/// "Settled: made of 4 approved snapshots (screenshots/app/build/changes, …)".
fn settled_label(names: &[String]) -> String {
    let mut dirs: Vec<&str> = names.iter().map(|n| n.rsplit_once('/').map_or(n.as_str(), |(d, _)| d)).collect();
    dirs.sort_unstable();
    dirs.dedup();
    let more = if dirs.len() > 1 { ", …" } else { "" };
    let n = names.len();
    let plural = if n == 1 { "" } else { "s" };
    format!("Settled: made of {n} approved snapshot{plural} ({}{more})", dirs.first().copied().unwrap_or_default())
}

/// The build's derived snapshots' hints, by snapshot id.
///
/// # Errors
/// On a database error.
pub async fn of_build(build: &Build) -> laravel::Result<HashMap<i64, Hint>> {
    let rules = rules(build);
    if rules.is_empty() {
        return Ok(HashMap::new());
    }
    let all = super::snapshots::of_build(build.id).await?;
    let mut out = HashMap::new();
    for (s, sources) in derived_of(&rules, &all) {
        let check = s.meta.get(CHECK).and_then(|v| v.as_str());
        let hint = match (s.review.as_deref(), s.meta.get(SOURCES), check) {
            (Some("approved"), Some(names), _) => {
                let names: Vec<String> = serde_json::from_value(names.clone()).unwrap_or_default();
                Hint { state: "settled", label: settled_label(&names) }
            }
            (None, _, Some("outside")) => {
                Hint { state: "outside", label: "Changed outside the screens it shows".to_string() }
            }
            (None, _, Some("inside")) if !sources.changes.is_empty() => {
                let (waiting, n) = (sources.waiting(), sources.changes.len() + sources.failed);
                Hint {
                    state: "waiting",
                    label: format!("Settles when its sources are approved: {waiting} of {n} still waiting"),
                }
            }
            _ => continue,
        };
        out.insert(s.id, hint);
    }
    Ok(out)
}

/// For the check: "3 derived snapshots settled with the snapshots they show.", or `None`.
///
/// # Errors
/// On a database error.
pub async fn summary(build_id: i64) -> laravel::Result<Option<String>> {
    let n: i64 = db::query!(
        "SELECT COUNT(*) FROM snapshots WHERE build_id = {build_id} AND review = 'approved' \
           AND jsonb_exists(meta, {SOURCES}::TEXT)"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    Ok(match n {
        0 => None,
        1 => Some("1 derived snapshot settled with the snapshots it shows.".to_string()),
        _ => Some(format!("{n} derived snapshots settled with the snapshots they show.")),
    })
}

#[cfg(test)]
mod tests {
    use super::{settled_label, unprovable};

    #[test]
    fn a_page_its_regions_cant_vouch_for_is_outside() {
        assert!(!unprovable(false, 3, 500));
        assert!(unprovable(true, 3, 500), "a size change");
        assert!(unprovable(false, 200, 500), "regions cut short at the diff's cap");
        assert!(unprovable(false, 0, 1), "changed pixels with no region");
    }

    #[test]
    fn a_settled_label_names_where_its_sources_are() {
        let names = |n: &[&str]| n.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(settled_label(&names(&["app/a/1440"])), "Settled: made of 1 approved snapshot (app/a)");
        assert_eq!(
            settled_label(&names(&["app/b/1", "app/a/1", "app/a/2"])),
            "Settled: made of 3 approved snapshots (app/a, …)"
        );
    }
}
