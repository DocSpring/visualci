//! Derived snapshots (`derived` in visualci.yml, `visualci_core::derived`): pictures of other snapshots, such as a
//! landing page showing the app's screens. The uploader says where the picture draws each source, by name
//! (`meta.derived_rects`). A derived snapshot's change settles, approved by VisualCI, when:
//! - its rectangles are the ones its approved version had (a moved or widened one proves nothing);
//! - every changed pixel lies inside them, and every rectangle whose pixels changed draws a source that changed in the
//!   build: a tile whose screen didn't change stays as it was;
//! - every source is approved or unchanged, and none failed;
//! - nothing in the build failed, and its `visualci.yml` item, when it has one, is approved.
//!
//! [`mark`] checks the pixels while the build compares. [`apply`] settles at the conclusion and again whenever a review
//! changes what's approved; a settled snapshot whose grounds no longer hold waits again. Without rectangles it's an
//! ordinary change. A settled snapshot is approved with a `derived` baseline and names its sources in
//! `meta.derived_sources`.

use std::collections::{BTreeSet, HashMap};

use laravel::db;
use visualci_core::derived::{Compiled, intersection, outside, rects};

use super::matching::{Images, changed_images, page_changes, unchanged_in};
use super::snapshots::{is_change, is_config_item};
use crate::models::{Build, Snapshot};
use crate::storage::BlobStore;

/// Set while comparing: `inside`, `outside`, or `moved` (its rectangles aren't its approved version's).
pub const CHECK: &str = "derived_check";
/// Set while comparing: the sources whose rectangles changed, by name.
pub const TOUCHED: &str = "derived_touched";
/// A settled snapshot's sources, by name.
pub const SOURCES: &str = "derived_sources";
/// `visualci_core::diff` keeps a page's 200 largest regions: a list that long may be missing some.
const MAX_REGIONS: usize = 200;

/// A file's `derived` rules as (pictures, source) glob pairs: settings whose pairs differ from their base's may settle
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

/// Where a derived snapshot draws each of its sources (`meta.derived_rects`, in its image's pixels), for the snapshot
/// page to outline with the source's name: `None` for a snapshot no `derived` rule of its build names, or one that
/// named no rectangles. A reviewer approving a rule's first picture sees what each part of it stands for.
#[must_use]
pub fn shown(build: &Build, snapshot: &Snapshot) -> Option<Vec<serde_json::Value>> {
    if !rules(build).iter().any(|r| r.is_derived(&snapshot.name)) {
        return None;
    }
    let list = rects(&snapshot.meta)?;
    let rect = |s: visualci_core::derived::Shown| {
        let r = s.region;
        serde_json::json!({ "x": r.x, "y": r.y, "width": r.width, "height": r.height, "source": s.source })
    };
    Some(list.into_iter().map(rect).collect())
}

/// Drop what an uploader's `meta` says in the check's own keys: only [`mark`] says it. Before [`mark`], and never
/// skipped: a failure fails the run.
///
/// # Errors
/// On a database error.
pub async fn clear(build: &Build) -> laravel::Result<()> {
    let id = build.id;
    db::query!(
        "UPDATE snapshots SET meta = meta - {CHECK}::TEXT - {TOUCHED}::TEXT WHERE build_id = {id} \
           AND (jsonb_exists(meta, {CHECK}::TEXT) OR jsonb_exists(meta, {TOUCHED}::TEXT))"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE snapshots SET meta = meta - {SOURCES}::TEXT WHERE build_id = {id} AND review IS NULL \
           AND jsonb_exists(meta, {SOURCES}::TEXT)"
    )
    .update()
    .await?;
    Ok(())
}

/// Mark each changed derived snapshot with where it changed ([`CHECK`], [`TOUCHED`]). Returns how many changed only
/// inside their rectangles.
///
/// # Errors
/// On a database or blob store error.
pub async fn mark(store: &BlobStore, build: &Build, anchored: bool) -> laravel::Result<usize> {
    let rules = rules(build);
    // With no approved build to compare the rules with, nobody has reviewed them: nothing settles by them
    if rules.is_empty() || !anchored {
        return Ok(0);
    }
    let changed = changed_images(build.id).await?;
    let mut images = Images::new(store);
    let mut inside = 0;
    for s in changed.iter().filter(|s| !s.sourced && !is_config_item(s) && rules.iter().any(|r| r.is_derived(&s.name)))
    {
        let Some(shown) = rects(&s.meta) else { continue };
        images.clear();
        let base = match s.base_snapshot_id {
            Some(id) => Snapshot::find(id).await?.and_then(|b| rects(&b.meta)),
            None => None,
        };
        let (check, touched) = if base.as_ref() == Some(&shown) {
            check_pixels(&mut images, s, &shown).await?
        } else {
            ("moved", BTreeSet::new())
        };
        let (sid, touched) = (s.id, serde_json::json!(touched));
        db::query!(
            "UPDATE snapshots SET meta = meta || jsonb_build_object({CHECK}::TEXT, {check}::TEXT, {TOUCHED}::TEXT, \
               {touched}::JSONB) WHERE id = {sid}"
        )
        .update()
        .await?;
        inside += usize::from(check == "inside");
    }
    Ok(inside)
}

/// Whether every changed pixel lies inside the rectangles (`inside`, else `outside`), and the sources whose rectangles
/// have changed pixels.
async fn check_pixels(
    images: &mut Images<'_>,
    s: &Snapshot,
    shown: &[visualci_core::derived::Shown],
) -> laravel::Result<(&'static str, BTreeSet<String>)> {
    // Every changed page has its diff read here, or nothing is vouched for
    let pages = page_changes(s.id).await?;
    let sid = s.id;
    let changed_pages: i64 =
        db::query!("SELECT COUNT(*) FROM snapshot_pages WHERE snapshot_id = {sid} AND state = 'changed'")
            .scalar()
            .await?
            .unwrap_or(0);
    let mut within = !pages.is_empty()
        && super::composition::pages_match(s.id).await?
        && i64::try_from(pages.len()).is_ok_and(|n| n == changed_pages);
    let regions: Vec<_> = shown.iter().map(|r| r.region).collect();
    let mut touched = BTreeSet::new();
    for page in &pages {
        if !within || unprovable(page.size_changed, page.regions.len(), page.changed_pixels) {
            within = false;
            break;
        }
        let out: Vec<_> = page.regions.iter().flat_map(|r| outside(*r, &regions)).collect();
        within = out.is_empty() || unchanged_in(images, page, &out).await;
        for r in &page.regions {
            for one in shown {
                if touched.contains(&one.source) {
                    continue;
                }
                if let Some(both) = intersection(*r, one.region)
                    && !unchanged_in(images, page, &[both]).await
                {
                    touched.insert(one.source.clone());
                }
            }
        }
    }
    Ok((if within && !touched.is_empty() { "inside" } else { "outside" }, touched))
}

/// Whether a changed page's regions can't vouch for where it changed: it changed size (its regions say nothing about
/// the rest of it), its list of regions may have been cut short (the diff keeps the 200 largest), or it has changed
/// pixels and no region to test.
fn unprovable(size_changed: bool, regions: usize, changed_pixels: u64) -> bool {
    size_changed || regions >= MAX_REGIONS || (changed_pixels > 0 && regions == 0)
}

/// A derived snapshot's sources in the build (every rule that names it): their changes, and how many failed.
struct Sources<'a> {
    changes: Vec<&'a Snapshot>,
    failed: usize,
}

impl Sources<'_> {
    fn waiting(&self) -> usize {
        self.failed + self.changes.iter().filter(|s| s.review.as_deref() != Some("approved")).count()
    }

    /// Whether each changed rectangle's source has new pixels in the build: changed or added. An approved removal
    /// approves no pixels, so it can't vouch for a tile.
    fn redrawn(&self, touched: &[String]) -> bool {
        touched.iter().all(|t| self.changes.iter().any(|c| &c.name == t && c.state != "removed"))
    }

    /// Whether the change settles on these sources: each changed rectangle's source was redrawn, and every one of
    /// them is approved.
    fn settle(&self, touched: &[String]) -> bool {
        self.waiting() == 0 && !touched.is_empty() && self.redrawn(touched)
    }
}

/// Each changed derived snapshot of the build with its sources. No derived snapshot, of any rule, is a source: one
/// settling on another that settled would have to unsettle in step with it.
fn derived_of<'a>(rules: &[Compiled], all: &'a [Snapshot]) -> Vec<(&'a Snapshot, Sources<'a>)> {
    let mut out = Vec::new();
    for s in all.iter().filter(|s| s.state == "changed" && !s.sourced && !is_config_item(s)) {
        let mine: Vec<&Compiled> = rules.iter().filter(|r| r.is_derived(&s.name)).collect();
        if mine.is_empty() {
            continue;
        }
        let sources: Vec<&Snapshot> = all
            .iter()
            .filter(|o| !is_config_item(o) && !rules.iter().any(|r| r.is_derived(&o.name)))
            .filter(|o| mine.iter().any(|r| r.is_source(&o.name)))
            .collect();
        let failed = sources.iter().filter(|o| o.state == "failed").count();
        out.push((s, Sources { changes: sources.into_iter().filter(|o| is_change(o)).collect(), failed }));
    }
    out
}

fn names(meta: &serde_json::Value, key: &str) -> Vec<String> {
    meta.get(key).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

/// Settle the derived snapshots whose grounds hold now, and unsettle those whose no longer do. Returns how many it
/// settled. The caller works out the build's review state afterwards.
///
/// # Errors
/// On a database error.
pub async fn apply(build: &Build) -> laravel::Result<usize> {
    let rules = rules(build);
    if rules.is_empty() {
        return Ok(0);
    }
    let all = super::snapshots::of_build(build.id).await?;
    // A build with a failure is reviewed for nothing, and a pending `visualci.yml` item may be what adds the rule
    let blocked = all.iter().any(|s| s.state == "failed")
        || all.iter().any(|s| is_config_item(s) && is_change(s) && s.review.as_deref() != Some("approved"));
    let mut settled = 0;
    for (s, sources) in derived_of(&rules, &all) {
        let sid = s.id;
        let touched = names(&s.meta, TOUCHED);
        let holds = !blocked && sources.settle(&touched);
        if s.review.is_none() && s.meta.get(CHECK).and_then(|v| v.as_str()) == Some("inside") && holds {
            let key = [(s.name.clone(), s.platform.clone())];
            if !super::comments::open_on(build.project_id, &build.branch, &key).await?.is_empty() {
                continue;
            }
            let touched = serde_json::json!(touched);
            db::query!(
                "UPDATE snapshots SET review = 'approved', meta = meta || jsonb_build_object({SOURCES}::TEXT, \
                   {touched}::JSONB), updated_at = now() WHERE id = {sid}"
            )
            .update()
            .await?;
            super::baselines::record(build, &[s], None, None, "derived").await?;
            settled += 1;
        } else if s.meta.get(SOURCES).is_some() && s.review.as_deref() == Some("approved") && !holds {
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
    /// `settled`, `waiting` (on its sources), `outside` (changed outside the screens it shows, or a screen that
    /// didn't change) or `moved` (where it shows them moved since its approved version).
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
            (Some("approved"), Some(_), _) => Hint { state: "settled", label: settled_label(&names(&s.meta, SOURCES)) },
            (None, _, Some("outside")) => {
                Hint { state: "outside", label: "Changed outside the screens it shows".to_string() }
            }
            (None, _, Some("moved")) => {
                Hint { state: "moved", label: "The screens it shows moved since its approved version".to_string() }
            }
            // A tile changed whose screen didn't: the picture shows something nobody approved there
            (None, _, Some("inside")) if !sources.redrawn(&names(&s.meta, TOUCHED)) => {
                Hint { state: "outside", label: "Changed where it shows a screen that didn't change".to_string() }
            }
            (None, _, Some("inside")) => {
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
