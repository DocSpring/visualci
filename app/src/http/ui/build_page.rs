//! The build page's read (`GET …/builds/{number}`): the build, its snapshots with their hints, and its reviews. While
//! a build processes, the page asks again on every change, so it can ask for only the snapshots that changed since its
//! last read (sc-10101).

use std::collections::HashMap;

use axum::response::Response;
use laravel::auth::Auth;
use laravel::db;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Deserialize;
use serde_json::json;

use super::builds::{build_by_number, can_review, review_refused, reviews_of};
use super::projects::build_summary;
use super::{Result, respond, rfc3339, signed_in, viewer_project};
use crate::domain::build_settings::BuildSettings;
use crate::domain::{self, detail, snapshots as snaps};
use crate::models::{Blob, Build, Snapshot, User};
use crate::storage::BlobStore;

#[derive(Deserialize)]
pub struct BuildQuery {
    /// The `read_at` of the page's last read: only the snapshots that changed since then.
    since: Option<String>,
}

/// How far before the oldest open transaction's start a read's cursor goes. A raw write stamps `updated_at` with its
/// transaction's start, and commits later: the cursor must come before any write this read can't see yet. A model
/// write stamps it with the app's clock before it has a connection, so a pod's clock running behind the database's, or
/// a long wait for a connection, can stamp a row before the cursor: the page's full read every minute while the build
/// processes, and once it's done, puts such a row right.
const CURSOR_MARGIN_SECONDS: i32 = 5;

/// Where the next read starts: the database's clock, or the start of the oldest transaction still open (a row it
/// writes is stamped with that start but isn't visible yet), less [`CURSOR_MARGIN_SECONDS`]. Taken before anything
/// is read, so a change made during this read is in the next one too.
async fn read_cursor() -> Result<Timestamp> {
    let row = db::query!(
        "SELECT LEAST(now(), (SELECT min(xact_start) FROM pg_stat_activity WHERE datname = current_database())) \
           - make_interval(secs => {CURSOR_MARGIN_SECONDS}) AS at"
    )
    .select_one()
    .await?;
    Ok(row.map(|r| r.try_get("at")).transpose()?.unwrap_or_else(|| laravel::now().timestamp()))
}

/// The build's snapshots whose rows changed at or after `since`, a sourced group's included (its rows change with
/// the build they're read from).
async fn changed_since(build_id: i64, since: Timestamp) -> Result<Vec<Snapshot>> {
    Ok(db::query!("SELECT * FROM effective_snapshots WHERE build_id = {build_id} AND updated_at >= {since}")
        .select_as()
        .await?)
}

/// Whether a read since `since` can be partial: a group read from another build since then brings rows whose own
/// `updated_at` is older, so the page needs a full read.
async fn partial_ok(build_id: i64, since: Timestamp) -> Result<bool> {
    let added = db::query!("SELECT 1 FROM build_groups WHERE build_id = {build_id} AND created_at >= {since} LIMIT 1")
        .select()
        .await?;
    Ok(added.is_empty())
}

/// `GET …/builds/{number}`: the build, its snapshots in review order (the largest change first, then added, removed
/// and the rest) with their hints, and its reviews. With `since` (an earlier read's `read_at`), while the build
/// processes, only the snapshots
/// that changed since then, marked `partial`, with `count`, how many the build has, so the page can tell when its
/// merged list is missing some (or has some too many) and read it all again. Every read returns `read_at`, the next
/// read's `since`.
pub async fn show_build(
    auth: Auth<User>,
    Params((org, project, number)): Params<(String, String, i32)>,
    axum::extract::Query(q): axum::extract::Query<BuildQuery>,
) -> Response {
    respond(
        async {
            let user = signed_in(&auth).await?;
            super::note_demo(user.as_ref(), &org, &project).await;
            let viewer = viewer_project(user.as_ref(), &org, &project).await?;
            let (project, member, role) = (&viewer.project, viewer.member, viewer.role);
            let own = build_by_number(project, number).await?;
            // A build that shows another's result (`reruns::follow`) shows that build in full (its snapshots, counts,
            // base, review state and reviews) under its own number, branch and commit: its own snapshots were never
            // compared. Review actions go to the followed build (`follows`).
            let followed = match own.covered_by_build_id {
                Some(id) => Build::find(id).await?.filter(|b| b.project_id == project.id),
                None => None,
            };
            let build = followed.clone().unwrap_or_else(|| own.clone());
            let read_at = read_cursor().await?;
            // A build that's done is read whole: concluding moves rows into groups read from earlier builds
            // (`groups::source_unchanged`, whose rows keep their own older `updated_at`), and the page's last read of
            // it should hold every hint fresh.
            let processing = matches!(build.state.as_str(), "receiving" | "processing");
            let since = match q.since.as_deref().and_then(|t| t.parse::<Timestamp>().ok()) {
                Some(t) if processing && partial_ok(build.id, t).await? => Some(t),
                _ => None,
            };
            let (mut list, sizes) = if let Some(since) = since {
                let list = changed_since(build.id, since).await?;
                let own: Vec<i64> = list.iter().filter(|s| !s.sourced).map(|s| s.id).collect();
                let sizes = detail::change_sizes_of(&own).await?;
                (list, sizes)
            } else {
                (snaps::of_build(build.id).await?, detail::change_sizes(build.id).await?)
            };
            detail::sort_for_review(&mut list, &sizes, detail::ReviewOrder::Change);
            let inherited = domain::inherited::of_build(&build, project).await?;
            // Its changes the base branch already has: read once, for the rows and the line
            let on_main = domain::on_main::of_build(&build).await?;
            let groups = domain::change_groups::of_build(build.id).await?;
            let rows = rows_of(&build, member, &list, &sizes, inherited.as_ref(), on_main.clone(), &groups).await?;
            let base_number = match build.base_build_id {
                Some(id) => Build::find(id).await?.map(|b| b.number),
                None => None,
            };
            let mut summary = build_summary(&build, member);
            let mine = build_summary(&own, member);
            for key in ["number", "branch", "commit_sha", "pr_number", "environment_info", "created_at"] {
                summary[key] = mine[key].clone();
            }
            summary["base_build_number"] = json!(base_number);
            // A newer build of its branch waits in its place: the page links to it
            summary["replaced_by"] =
                json!(domain::waiting::replaced_by(std::slice::from_ref(&build)).await?.get(&build.id));
            // The forge's pages for its pull request and commit, with the build: the header draws them at once, not
            // after the project's own read (which drew it twice: plain "#1", then "#1 on GitHub")
            summary["forge"] = forge_links(project, mine["pr_number"].as_i64(), mine["commit_sha"].as_str());
            summary["ci_mode"] = json!(BuildSettings::shown(project, &build).ci_mode());
            summary["config"] = json!(build.config);
            // The shown build's warnings, but those that say which build a build follows: the notice says it. Why
            // this one follows (`kind`) is in its own warning, naming the build it follows now; a twin or a covered
            // rerun is of the same commit, so after a supersede moved it on to another commit's build it only shows
            // that build's result.
            let warnings: Vec<String> = domain::build_settings::warnings_of(project, &build)
                .into_iter()
                .filter(|w| domain::reruns::followed_in(w).is_none())
                .collect();
            summary["follows"] = json!(followed.as_ref().map(|f| {
                let kind = domain::build_settings::warnings_of(project, &own)
                    .iter()
                    .find_map(|w| domain::reruns::follow_kind(w, f.number))
                    .filter(|k| *k == "behind" || f.commit_sha == own.commit_sha);
                json!({ "build": f.number, "kind": kind })
            }));
            summary["warnings"] = json!(warnings);
            // The branch's open build-level threads (a rejection's comment): shown above the snapshots, and approving
            // resolves them ("Resolve and approve").
            let notes: Vec<serde_json::Value> = domain::comments::list(project.id, &build.branch, None, false)
                .await?
                .into_iter()
                .filter(|t| t["scope"] == "build")
                .collect();
            summary["review_notes"] = json!(notes);
            summary["error"] = json!(build.error);
            // What its list of snapshots doesn't say (sent nothing on purpose, visualci.yml could hide changes)
            summary["notes"] = json!(domain::summary::notes_line(&build).await?);
            // Its changes the base branch already has, counted apart (the rows say which)
            summary["already_on_main"] = json!(domain::on_main::line(&build, &on_main).await?);
            summary["inherited"] = json!(inherited.as_ref().map(domain::inherited::Inherited::json));
            // A large suite's groups (sc-8868): how many matched their baselines and were carried forward.
            summary["groups"] = json!(domain::groups::summary(&build).await?);
            // The same change on several snapshots, each group once: its id, size and how many wait for review.
            summary["change_groups"] = json!(
                groups
                    .groups
                    .iter()
                    .map(|g| json!({ "id": g.id, "count": g.snapshot_ids.len(), "unreviewed": g.unreviewed }))
                    .collect::<Vec<_>>()
            );
            // Rejected: how to clear it, and where a carried rejection came from (sc-10003)
            summary["rejected"] = json!(domain::rejections::of_build(&build).await?.as_ref().map(|h| h.json()));
            let mut out = json!({
                "build": summary, "snapshots": rows, "reviews": reviews_of(build.id).await?,
                "can_review": can_review(role),
                "review_refused": review_refused(project, user.as_ref(), role).await?,
                "read_at": rfc3339(read_at),
            });
            if since.is_some() {
                let build_id = build.id;
                let count = db::query!("SELECT count(*) AS n FROM effective_snapshots WHERE build_id = {build_id}")
                    .select_one()
                    .await?
                    .map_or(Ok(0), |r| r.try_get::<i64>("n"))?;
                out["partial"] = json!(true);
                out["count"] = json!(count);
            }
            Ok(out)
        }
        .await,
    )
}

/// The rows of `list` for the page, in its order, with their hints: page counts, thumbnails, matches and the rest.
/// Each lookup reads only these rows' data, so a read of a few changed rows stays small however large the build.
async fn rows_of(
    build: &Build,
    member: bool,
    list: &[Snapshot],
    sizes: &HashMap<i64, detail::ChangeSize>,
    inherited: Option<&domain::inherited::Inherited>,
    mut on_main: HashMap<i64, domain::on_main::OnMain>,
    groups: &domain::change_groups::Groups,
) -> Result<Vec<serde_json::Value>> {
    let store = BlobStore::current().await?;
    let unchanged: Vec<i64> = list.iter().filter(|s| s.state == "unchanged").map(|s| s.id).collect();
    let tolerated = domain::pages::tolerated_pixels(&unchanged).await?;
    // The limit those pages were within, for the pill's title (sc-10700): the build's settings, read only when needed.
    let project = if tolerated.is_empty() { None } else { crate::models::Project::find(build.project_id).await? };
    let settings = project.as_ref().map(|p| domain::build_settings::BuildSettings::shown(p, build));
    let mut elsewhere = domain::baselines::approved_elsewhere(build.id).await?;
    let ids: Vec<i64> = list.iter().filter_map(|s| s.baseline_id).collect();
    let notes = domain::baselines::local_notes(&ids).await?;
    let hints = domain::flaky::hints(build).await?;
    let mut matching = domain::matching::of_build(build.id).await?;
    let mut not_carried = domain::not_carried::of_build(build).await?;
    let mut derived = domain::derived::of_build(build).await?;
    let refs: Vec<&Snapshot> = list.iter().collect();
    // Page counts and thumbnails, without any page's text: a large build's texts don't belong in memory here.
    let pages_of = domain::pages::of_many_without_text(&refs).await?;
    let lines = text_line_counts(list).await?;
    // A removed snapshot has no pages of its own: its tile shows its base's image (sc-11495).
    let bases: Vec<i64> = list.iter().filter(|s| s.state == "removed").filter_map(|s| s.base_snapshot_id).collect();
    let bases =
        if bases.is_empty() { Vec::new() } else { Snapshot::query().filter(Snapshot::id.is_in(bases)).get().await? };
    let base_pages = domain::pages::of_many_without_text(&bases.iter().collect::<Vec<_>>()).await?;
    // Thumbnails: the first changed page (else the first within tolerance, else the first page), while its image
    // still exists (retention deletes old ones), checked in one query that also reads the image's average colour,
    // what its tile shows until it loads (sc-10575).
    let thumb_of = |s: &Snapshot| -> Option<String> {
        let removed = s.base_snapshot_id.filter(|_| s.state == "removed").and_then(|b| base_pages.get(&b));
        let pages = pages_of.get(&s.id).or(removed).map(Vec::as_slice).unwrap_or_default();
        let shown = |state: &str| pages.iter().find(|p| p.state == state);
        let page = shown("changed").or_else(|| shown("within_tolerance")).or(pages.first())?;
        page.head_image.clone().or_else(|| page.base_image.clone())
    };
    let wanted: Vec<String> = list.iter().filter_map(thumb_of).collect();
    let mut stored: HashMap<String, Option<String>> = HashMap::new();
    for chunk in wanted.chunks(10_000) {
        for b in Blob::query().filter(Blob::sha256.is_in(chunk.to_vec())).get().await? {
            stored.insert(b.sha256, b.color.filter(|c| !c.is_empty()));
        }
    }
    let render_ids: Vec<i64> = list.iter().filter_map(|s| s.render_id).collect();
    let render_warnings = domain::renders::warnings(&render_ids).await?;
    let mut rows = Vec::new();
    for s in list {
        let pages = pages_of.get(&s.id).map(Vec::as_slice).unwrap_or_default();
        let changed = pages.iter().filter(|p| p.state == "changed").count();
        let tolerated_pages = pages.iter().filter(|p| p.state == "within_tolerance").count();
        let not_compared = pages.iter().filter(|p| p.state == "not_compared").count();
        let counts = crate::domain::pages::side_counts(pages.iter().map(|p| (p.base_index, p.head_index)));
        let thumb_sha = thumb_of(s).filter(|sha| stored.contains_key(sha));
        let thumb = thumb_sha.as_ref().and_then(|sha| store.download_url(sha).ok());
        let thumb_color = thumb.as_ref().and(thumb_sha.as_ref()).and_then(|sha| stored.get(sha).cloned().flatten());
        // Text snapshots: lines added and removed by the change, for the build's list.
        let text_stats = (s.kind == "text").then(|| lines.get(&s.id).copied().unwrap_or((0, 0)));
        // Unchanged only because a mask, or the threshold, hid how its pages differ (sc-10932), or `pages` left out the
        // pages that differ (sc-12360).
        let hidden = (s.state == "unchanged")
            .then(|| {
                ["masked", "within_threshold", "not_compared"].into_iter().find(|h| pages.iter().any(|p| p.state == *h))
            })
            .flatten();
        let mut row = json!({
            "id": s.pid,
            "name": s.name,
            "platform": s.platform,
            "kind": s.kind,
            "environment": s.environment,
            "matched_environment": s.matched_environment,
            // It names who approved locally and on which machine: members only, like the build's environment.
            "baseline_note": s.baseline_id.filter(|_| member).and_then(|id| notes.get(&id).cloned()),
            "format": snaps::text_format(s).map(|f| f.as_str()),
            "lines_added": text_stats.map(|t| t.0),
            "lines_removed": text_stats.map(|t| t.1),
            "state": s.state,
            "review": s.review,
            "error": s.error,
            // The head's page count (the base's for a removed snapshot), and the base's: a comparison's rows
            // are aligned positions, more than either side's pages when pages were added and removed.
            "pages": crate::domain::pages::shown_count(counts),
            "base_pages": counts.0,
            "changed_pages": changed,
            // The pages a tolerance let through and the ones `pages` left out, for the row's count (pageCountOf)
            "tolerated_pages": tolerated_pages,
            "not_compared_pages": not_compared,
            "change": sizes.get(&s.id),
            // An unchanged snapshot with pages within its tolerance: the changed pixels they let through.
            "within_tolerance": tolerated.get(&s.id).filter(|_| s.state == "unchanged"),
            "hidden": hidden,
            "approved_elsewhere": elsewhere.remove(&s.id),
            "thumbnail_url": thumb,
            "thumbnail_color": thumb_color,
            "flaky": false,
            "matches": matching.remove(&s.id),
            "not_carried": not_carried.remove(&s.id),
            "already_on_main": on_main.remove(&s.id).map(|o| json!({ "branch": o.branch, "build": o.build, "label": o.label() })),
            "composed": domain::composition::of_snapshot(s),
            "derived": derived.remove(&s.id),
            "on_main_unreviewed": inherited.is_some_and(|i| i.snapshot_ids.contains(&s.id)),
            // The same change as other snapshots of the build: shown and reviewed with them (sc-12357).
            "change_group": groups.of_snapshot.get(&s.id),
        });
        // `flaky`, or `same_as_build`: the earlier build whose content it came back to.
        domain::flaky::show(&hints, s, &mut row);
        // Drawn, but not quite as the PDF is written (form fields with a fallback appearance, sc-10019).
        if let Some(warning) = s.render_id.and_then(|id| render_warnings.get(&id)) {
            row["warning"] = json!(warning);
        }
        if let Some(limit) = settings
            .as_ref()
            .filter(|_| s.state == "unchanged" && tolerated.contains_key(&s.id))
            .and_then(|b| b.tolerance(s))
        {
            row["max_changed"] = json!(limit.0.to_string());
            if limit.1 {
                row["max_changed_default"] = json!(true);
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

/// Lines added and removed in each changed text snapshot's first changed page, by snapshot id: only those pages'
/// texts are read, in one query for their hashes and one for the texts.
async fn text_line_counts(list: &[Snapshot]) -> Result<std::collections::HashMap<i64, (usize, usize)>> {
    let ids: Vec<i64> =
        list.iter().filter(|s| s.kind == "text" && !s.sourced && s.state == "changed").map(|s| s.id).collect();
    let mut firsts: Vec<(i64, Option<String>, Option<String>)> = Vec::new();
    for chunk in ids.chunks(10_000) {
        let chunk = chunk.to_vec();
        for r in db::query!(
            "SELECT DISTINCT ON (snapshot_id) snapshot_id, base_text_sha, head_text_sha FROM snapshot_pages \
             WHERE snapshot_id IN ({...chunk}) AND state = 'changed' ORDER BY snapshot_id, position"
        )
        .select()
        .await?
        {
            firsts.push((
                r.try_get("snapshot_id")?,
                r.try_get::<Option<String>>("base_text_sha")?,
                r.try_get::<Option<String>>("head_text_sha")?,
            ));
        }
    }
    let shas: Vec<String> = firsts.iter().flat_map(|(_, b, h)| [b.clone(), h.clone()]).flatten().collect();
    let texts = crate::storage::texts::load(&shas).await?;
    let text = |sha: &Option<String>| sha.as_ref().and_then(|s| texts.get(s)).map_or("", String::as_str);
    Ok(firsts
        .iter()
        .map(|(id, base, head)| {
            let d = visualci_core::text::page_diff(text(base), text(head), 0);
            (*id, (d.iter().filter(|l| l.tag == "+").count(), d.iter().filter(|l| l.tag == "-").count()))
        })
        .collect())
}

/// The repository's forge, its label and the pages of the build's pull (merge) request and commit there, or null when
/// the project has no repository on a forge VisualCI knows.
fn forge_links(project: &crate::models::Project, pr: Option<i64>, sha: Option<&str>) -> serde_json::Value {
    let Some(repo) = project.repository_url.as_deref().map(|r| r.trim_end_matches('/')) else {
        return serde_json::Value::Null;
    };
    let (label, pr_path, commit_path) = match project.forge.as_deref() {
        Some("github") => ("GitHub", "pull", "commit"),
        Some("gitlab") => ("GitLab", "-/merge_requests", "-/commit"),
        _ => return serde_json::Value::Null,
    };
    json!({
        "label": label,
        "pr_url": pr.map(|n| format!("{repo}/{pr_path}/{n}")),
        "commit_url": sha.map(|s| format!("{repo}/{commit_path}/{s}")),
    })
}
