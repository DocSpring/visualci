//! The JSON `visualci review`'s server answers: the hosted app's `/api/ui` shapes (frontend/src/api/types.ts) for one
//! organization (`local`), one project (the repository's folder) and one build (number 1, this run), so the app's
//! build and snapshot pages work unchanged.

use std::path::Path;

use serde_json::{Value, json};
use visualci_core::local::manifest::{Manifest, Page, Snapshot as Entry};
use visualci_core::local::{Kind, State};

pub const ORG: &str = "local";
pub const BUILD: u32 = 1;

/// A snapshot's id: the start of its name's SHA-256, so it's the same on every run.
#[must_use]
pub fn id(name: &str) -> String {
    visualci_core::sha256_hex(name.as_bytes())[..16].to_string()
}

/// One page of a snapshot as the server shows it: an image is one page.
pub struct PageView<'a> {
    /// 0-based, as the app numbers rows.
    pub position: u32,
    pub page: &'a Page,
}

impl PageView<'_> {
    /// Whether this run has a new image for it.
    #[must_use]
    pub fn has_head(&self) -> bool {
        self.page.new_file.is_some()
    }
}

#[must_use]
pub fn pages(e: &Entry) -> Vec<PageView<'_>> {
    e.pages.iter().map(|page| PageView { position: page.page.saturating_sub(1), page }).collect()
}

/// The run's facts that aren't in the manifest.
pub struct Run {
    pub project: String,
    pub branch: String,
    pub commit: String,
    pub created_at: String,
    pub user: String,
    pub config: Option<Value>,
    /// Where the references are, as the screens name them.
    pub references: String,
    /// What the run is compared with, for "against …": the reference folders, or the git revision for an in-place
    /// mapping.
    pub against: String,
    /// Whether the working tree had uncommitted changes when the review started: then the run isn't the commit's.
    pub dirty: bool,
}

/// The review each snapshot has had in this session, by name: `approved` or `rejected`.
pub type Reviews = std::collections::BTreeMap<String, &'static str>;

fn row_state(state: State) -> (&'static str, Option<&'static str>) {
    match state {
        State::Changed => ("changed", None),
        State::Added => ("added", None),
        State::Removed => ("removed", None),
        State::Masked => ("unchanged", Some("masked")),
        State::WithinThreshold => ("unchanged", Some("within_threshold")),
        State::NotCompared => ("unchanged", Some("not_compared")),
        State::Unchanged | State::WithinTolerance | State::Variant => ("unchanged", None),
    }
}

fn kind(k: Kind) -> &'static str {
    if k == Kind::Pdf { "document" } else { "image" }
}

fn needs_review(e: &Entry) -> bool {
    !e.state.passes()
}

pub fn summary(m: &Manifest, run: &Run, reviews: &Reviews) -> Value {
    let count = |f: &dyn Fn(&Entry) -> bool| m.snapshots.iter().filter(|e| f(e)).count();
    let waiting: Vec<&Entry> = m.snapshots.iter().filter(|e| needs_review(e)).collect();
    let review_state = if waiting.is_empty() {
        "none"
    } else if waiting.iter().any(|e| reviews.get(&e.name) == Some(&"rejected")) {
        "rejected"
    } else if waiting.iter().all(|e| reviews.get(&e.name) == Some(&"approved")) {
        "approved"
    } else {
        "pending"
    };
    json!({
        "number": BUILD,
        "name": "local",
        "branch": run.branch,
        "commit_sha": run.commit,
        "pr_number": null,
        "mode": "local",
        "environment": "local",
        "environment_info": { "user": run.user },
        "state": "completed",
        "review_state": review_state,
        "conclusion": if waiting.is_empty() { "unchanged" } else { "changes" },
        "stats": {
            "total": m.snapshots.len(),
            "unchanged": count(&|e| e.state.passes()),
            "changed": count(&|e| e.state == State::Changed),
            "added": count(&|e| e.state == State::Added),
            "removed": count(&|e| e.state == State::Removed),
            "ignored": 0, "failed": 0, "pending": 0, "config": 0,
        },
        "created_at": run.created_at,
    })
}

/// The address of a page's image: `head`, `base` or `overlay`.
#[must_use]
pub fn image_url(token: &str, e: &Entry, position: u32, side: &str) -> String {
    super::review_guard::signed(token, &format!("{}{}/{position}/{side}", super::review_guard::IMAGES, id(&e.name)))
}

fn row(token: &str, e: &Entry, reviews: &Reviews) -> Value {
    let (state, hidden) = row_state(e.state);
    let views = pages(e);
    let changed: Vec<&PageView> = views.iter().filter(|p| !p.page.state.passes()).collect();
    let change = changed
        .iter()
        .filter_map(|p| p.page.diff.as_ref())
        .max_by(|a, b| a.changed_fraction.total_cmp(&b.changed_fraction))
        .map(|d| json!({ "fraction": d.changed_fraction, "amount": d.changed_pixels }));
    let tolerance = views.iter().map(|p| p.page).find(|p| p.state == State::WithinTolerance);
    let head_pages = views.iter().filter(|p| p.has_head()).count();
    // The first page with an image in the results folder: verify copies only the pages that need approval (unless
    // review asked for all), so a PDF's unchanged first page may have none
    let thumbnail = views.iter().find_map(|p| {
        let side = if p.has_head() { "head" } else { p.page.reference_file.as_ref().map(|_| "base")? };
        Some(image_url(token, e, p.position, side))
    });
    json!({
        "id": id(&e.name),
        "name": e.name,
        "platform": "",
        "kind": kind(e.kind),
        "environment": if e.kind == Kind::Image { "local" } else { "" },
        "format": null, "lines_added": null, "lines_removed": null,
        "state": state,
        "review": reviews.get(&e.name).copied(),
        "error": null,
        "pages": if e.state == State::Removed { views.len() } else { head_pages },
        "base_pages": views.iter().filter(|p| p.page.reference_file.is_some()).count(),
        "changed_pages": changed.len(),
        "change": change,
        "hidden": hidden,
        "within_tolerance": tolerance.and_then(|c| c.diff.as_ref()).map(|d| d.changed_pixels),
        "approved_elsewhere": null,
        "thumbnail_url": if e.state == State::Removed { None } else { thumbnail },
        "flaky": false,
    })
}

/// The build, its rows, and `local`: where the references are, whether the tree was dirty, and what approving has
/// staged (`staged`, from git).
pub fn build(token: &str, m: &Manifest, run: &Run, reviews: &Reviews, staged: Vec<String>) -> Value {
    let mut build = summary(m, run, reviews);
    let detail = json!({
        "forge": null, "notes": null, "base_build_number": null, "ci_mode": "review", "error": null,
        "config": run.config, "warnings": [], "review_notes": [],
        "local": { "references": run.references, "against": run.against, "dirty": run.dirty, "staged": staged },
    });
    if let (Some(b), Some(d)) = (build.as_object_mut(), detail.as_object()) {
        b.extend(d.clone());
    }
    json!({
        "build": build,
        "snapshots": m.snapshots.iter().map(|e| row(token, e, reviews)).collect::<Vec<_>>(),
        "reviews": [],
        "can_review": true,
        "review_refused": null,
    })
}

fn page_row(token: &str, e: &Entry, p: &PageView) -> Value {
    let state = p.page.state;
    let (op, page_state) = match state {
        State::Added => ("inserted", "changed"),
        State::Removed => ("removed", "changed"),
        State::Changed => ("changed", "changed"),
        State::Unchanged => ("unchanged", "unchanged"),
        State::WithinThreshold => ("unchanged", "within_threshold"),
        State::Masked => ("unchanged", "masked"),
        State::WithinTolerance => ("unchanged", "within_tolerance"),
        State::Variant => ("unchanged", "variant"),
        State::NotCompared => ("changed", "not_compared"),
    };
    let has_head = p.has_head() && state != State::Removed;
    let has_base = p.page.reference_file.is_some();
    let diff = p.page.diff.as_ref();
    json!({
        "position": p.position,
        "op": op,
        "state": page_state,
        // Where the page is on each side, whether or not the results folder holds its image (a report of a run that
        // copied only the pages to approve)
        "head_index": (state != State::Removed).then_some(p.position),
        "base_index": (state != State::Added).then_some(p.position),
        "head_url": has_head.then(|| image_url(token, e, p.position, "head")),
        "base_url": has_base.then(|| image_url(token, e, p.position, "base")),
        "overlay_url": p.page.diff_file.is_some().then(|| image_url(token, e, p.position, "overlay")),
        "expired": false,
        "base_size": null,
        "head_size": null,
        "diff": diff,
        "text_diff": [],
    })
}

pub fn snapshot(token: &str, e: &Entry, reviews: &Reviews) -> Value {
    let (state, _) = row_state(e.state);
    json!({
        "can_review": true,
        "review_refused": null,
        "threads": [],
        "build_number": BUILD,
        "previous": null,
        "against": "baseline",
        "snapshot": {
            "id": id(&e.name), "name": e.name, "platform": "", "kind": kind(e.kind), "format": null,
            "state": state, "review": reviews.get(&e.name).copied(), "error": null, "meta": {},
        },
        "pages": pages(e).iter().map(|p| page_row(token, e, p)).collect::<Vec<_>>(),
        "moved_lines": [],
        "text": null,
    })
}

pub fn me(run: &Run) -> Value {
    json!({
        "user": { "name": run.user, "email": "", "login": null, "identities": [], "avatar_url": null },
        "forges": [],
        "organizations": [{ "slug": ORG, "name": "Local", "role": "admin", "plan": { "id": "local", "name": "Local" } }],
        "notifications": { "low_credits": false, "receipts": false },
    })
}

pub fn project(m: &Manifest, run: &Run, reviews: &Reviews) -> Value {
    let pdf = m.snapshots.iter().any(|e| e.kind == Kind::Pdf);
    json!({
        "project": {
            "slug": run.project, "name": run.project, "forge": null, "repository_url": null,
            "forge_app_installed": false, "forge_webhook_at": null, "gallery_enabled": false,
            "tokens_can_approve": false, "approvers_mode": "except", "cant_approve": [], "approvers": [],
            "comment_when_unchanged": false, "receive_timeout_minutes": 0, "webhook": null, "public": false,
            "repository_public": false, "open_source": false, "open_source_note": null, "open_source_pool": false,
            "open_source_withdrawn": false,
            "notice": "Local: references are where visualci.yml's local.snapshots say",
            "default_branch": run.branch, "ci_mode": "review", "renderer": "mutool", "dpi": 140,
            "threshold": null, "max_changed": null, "ignore_anti_aliasing": null, "ignore_rules": [],
        },
        "builds": [summary(m, run, reviews)],
        "tokens": [],
        "role": "admin",
        "member": true,
        "repository_seen_in_ci": null,
        "has_documents": pdf,
        "gallery": { "enabled": false, "manifest_url": null, "items": [], "versions": [] },
    })
}

/// The project's slug: the repository folder's name, in lowercase letters, digits and dashes.
#[must_use]
pub fn slug(base: &Path) -> String {
    let name = base.file_name().and_then(|n| n.to_str()).unwrap_or("project");
    let slug: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() { "project".into() } else { slug }
}
