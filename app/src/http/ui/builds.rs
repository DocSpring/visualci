//! A build in the web app: its snapshots in review order with their hints, a snapshot's comparison, reviewing (the
//! whole build, some snapshots, or one page as a variant or an ignored change) and a pull request's changeset.

use axum::response::Response;
use laravel::auth::Auth;
use laravel::db;
use laravel::prelude::*;

use crate::http::api::Body;
use laravel::str::Uuid;
use serde::Deserialize;
use serde_json::{Value, json};

use super::projects::build_summary;
use super::{Result, UiError, member_project, need, required, respond, rfc3339, signed_in, viewer_project};
use crate::auth::Role;
use crate::domain::build_settings::BuildSettings;
use crate::domain::review_notes::Request;
use crate::domain::{self, detail, snapshots as snaps};
use crate::models::{Build, Project, Snapshot, User};
use crate::storage::BlobStore;

pub fn routes(route: &mut Router) {
    route.get("/api/ui/orgs/{org}/projects/{project}/builds/{number}", super::build_page::show_build);
    route.get("/api/ui/orgs/{org}/projects/{project}/pulls/{number}", pr_changeset);
    route.post("/api/ui/orgs/{org}/projects/{project}/builds/{number}/review", review);
    route.get("/api/ui/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}", show_snapshot);
    route.post(
        "/api/ui/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}/pages/{position}/{action}",
        page_action,
    );
    route.delete(
        "/api/ui/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}/pages/{position}/{action}",
        undo_page_action,
    );
}

pub(super) async fn build_by_number(project: &Project, number: i32) -> Result<Build> {
    Build::query()
        .filter(Build::project_id.eq(project.id) & Build::number.eq(number))
        .first()
        .await?
        .ok_or_else(UiError::not_found)
}

/// Read-only members and visitors to a public project (the demo) see no review buttons.
pub(super) fn can_review(role: Role) -> bool {
    role >= Role::Member
}

/// Why a member who may comment still can't review here (the project's approver lists), for the page to show in
/// place of its review buttons; `None` when they can, or can't comment either ([`can_review`]).
pub(super) async fn review_refused(project: &Project, user: Option<&User>, role: Role) -> Result<Option<String>> {
    let Some(user) = user.filter(|_| can_review(role)) else { return Ok(None) };
    let actor = domain::approvers::Actor::Person { user_id: user.id, role };
    // A GitHub team check that fails (an outage, a rate limit) hides the buttons rather than the page; reviewing itself
    // stays refused until it can be checked.
    match domain::approvers::may_review(project, actor, "approve").await {
        Ok(may) => Ok(may.err()),
        Err(e) => {
            tracing::warn!(project = project.id, error = %e, "couldn't check whether the viewer may review");
            Ok(Some(
                "VisualCI couldn't check your GitHub teams just now, so reviewing is off: reload to try again".into(),
            ))
        }
    }
}

/// A build's reviews, newest first: who, through which app and agent, what and when.
pub(super) async fn reviews_of(build_id: i64) -> Result<Vec<Value>> {
    let rows = db::query!(
        "SELECT r.action, jsonb_array_length(r.snapshot_ids) AS snapshots, r.source, r.note, r.client_name, r.agent, \
           r.token_name, r.agent_named, r.created_at, u.name AS user_name, \
           (SELECT i.login FROM identities i WHERE i.user_id = u.id ORDER BY i.id LIMIT 1) AS login \
         FROM reviews r LEFT JOIN users u ON u.id = r.user_id WHERE r.build_id = {build_id} ORDER BY r.id DESC"
    )
    .select()
    .await?;
    let mut out = Vec::new();
    for r in rows {
        let get = |c: &str| r.try_get::<Option<String>>(c).ok().flatten();
        let (source, client, agent, token, user_name) =
            (r.try_get::<String>("source")?, get("client_name"), get("agent"), get("token_name"), get("user_name"));
        let named = r.try_get::<bool>("agent_named").unwrap_or_default();
        let by = domain::reviews::by(
            &source,
            client.as_deref(),
            agent.as_deref(),
            token.as_deref(),
            user_name.as_deref(),
            named,
        );
        let created_at: laravel::time::Timestamp = r.try_get("created_at")?;
        out.push(json!({
            "action": r.try_get::<String>("action")?,
            "snapshots": r.try_get::<i32>("snapshots").unwrap_or_default(),
            "by": by,
            "source": source,
            "note": get("note"),
            "user": user_name.map(|name| json!({ "name": name, "login": get("login") })),
            "client": client,
            "agent": agent,
            // The token it came through, still there when a named agent leads `by`
            "token": token,
            "created_at": rfc3339(created_at),
        }));
    }
    Ok(out)
}

#[derive(Deserialize)]
pub struct SnapshotQuery {
    /// Unchanged lines around each change in text diffs: a number, or `all` for the whole text.
    context: Option<String>,
    /// `previous`: compare the new side with the previous build of the branch instead of the baseline (a view only).
    against: Option<String>,
}

/// How long the "previous build" view waits for a compare slot before it answers 429 (the page tries again).
const VIEW_SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// `GET …/builds/{number}/snapshots/{pid}`: one snapshot's comparison, page by page, with its comment threads.
pub async fn show_snapshot(
    auth: Auth<User>,
    Params((org, project, number, pid)): Params<(String, String, i32, Uuid)>,
    axum::extract::Query(q): axum::extract::Query<SnapshotQuery>,
) -> Response {
    respond(
        async {
            let user = signed_in(&auth).await?;
            let viewer = viewer_project(user.as_ref(), &org, &project).await?;
            let (project, member, role) = (&viewer.project, viewer.member, viewer.role);
            let store = BlobStore::current().await?;
            let build = build_by_number(project, number).await?;
            let snapshot = snaps::in_build(build.id, pid).await?.ok_or_else(UiError::not_found)?;
            let context = match q.context.as_deref() {
                Some("all") => usize::MAX / 2,
                Some(n) => n.parse().unwrap_or(detail::DEFAULT_CONTEXT).min(1000),
                None => detail::DEFAULT_CONTEXT,
            };
            // "Compared with: Previous build": the newest earlier build of this snapshot on the branch. Review, the
            // check and credits always use the baseline; this only changes what's shown.
            let previous = detail::earlier(&snapshot, &build, None).await?;
            let against = match (q.against.as_deref(), &previous) {
                (Some("previous"), Some((b, s))) => Some((b, s)),
                _ => None,
            };
            // A view of a compared build: a file that no longer validates is in the build's warnings.
            let settings = BuildSettings::shown(project, &build);
            let shown = match against {
                Some((_, earlier)) => {
                    // Diffs computed here, in the request (each holding both files, up to 64 MiB a side): in one of the
                    // process's compare slots, like an early comparison, so a few viewers can't pass the web pod's
                    // memory together (sc-10076).
                    let slots = crate::http::api::compare_slots::compare_slots();
                    let work = detail::review_detail_against(&snapshot, &store, earlier, &settings, context);
                    // Someone who isn't a member (a public project's visitor) never queues ahead of a customer.
                    let done = if member {
                        crate::http::api::compare_slots::in_compare_slot(slots, VIEW_SLOT_WAIT, work).await
                    } else {
                        crate::http::api::compare_slots::in_visitor_slot(slots, VIEW_SLOT_WAIT, work).await
                    };
                    done.ok_or_else(|| {
                        UiError::too_many_requests("Comparing with the previous build is busy: try again in a moment")
                    })??
                }
                None => detail::review_detail(&snapshot, &store, context).await?,
            };
            let previous_json = previous.as_ref().map(|(b, s)| json!({ "build": b.number, "snapshot": s.pid }));
            let threads = domain::comments::list(
                project.id,
                &build.branch,
                Some((snapshot.name.as_str(), snapshot.platform.as_str())),
                true,
            )
            .await?;
            let mut body = json!({
                "build_number": build.number,
                "previous": previous_json,
                "against": if against.is_some() { "previous" } else { "baseline" },
                "can_review": can_review(role),
                "review_refused": review_refused(project, user.as_ref(), role).await?,
                "snapshot": {
                    "id": snapshot.pid, "name": snapshot.name, "platform": snapshot.platform, "kind": snapshot.kind,
                    "format": snaps::text_format(&snapshot).map(|f| f.as_str()),
                    "state": snapshot.state, "review": snapshot.review, "error": snapshot.error,
                    "meta": snapshot.meta,
                    "ignore_rules": (snapshot.kind == "text").then(|| settings.applied_rules(&snapshot)),
                    // A derived picture's rectangles, each with the source it draws (`derived` in visualci.yml)
                    "derived_rects": domain::derived::shown(&build, &snapshot),
                },
                "pages": shown.pages,
                "moved_lines": shown.moved,
                "text": shown.text,
                // Comment threads on this snapshot of the build's branch, resolved ones too (the page folds them).
                "threads": threads,
            });
            // Drawn, but not quite as the PDF is written (sc-10019), or encrypted, with what changed (sc-10569).
            let (render, base) = (snapshot.render_id, snapshot.base_snapshot_id);
            domain::structure::show(render, base, &snapshot.state, &mut body["snapshot"]).await?;
            // The hints the build page shows beside it: unstable, flaky? or "Same as build #N".
            domain::flaky::show(&domain::flaky::hints(&build).await?, &snapshot, &mut body["snapshot"]);
            Ok(body)
        }
        .await,
    )
}

#[derive(Deserialize)]
pub struct ReviewParams {
    action: String,
    snapshot_ids: Option<Vec<Uuid>>,
    /// `added`, `changed` or `matching`: only the build's new, changed, or matching snapshots.
    only: Option<String>,
    /// A change group's id: the snapshots whose change is the same (`domain::change_groups`).
    group: Option<String>,
    /// Why: the review's note.
    note: Option<String>,
    /// With `approve`: resolve the branch's open build-level threads first ("Resolve and approve").
    #[serde(default)]
    resolve: bool,
}

/// The build changed: its forge check, PR comment and live updates follow; and the older builds a review superseded,
/// and the pull request builds whose only changes it approved.
async fn changed(build: &Build) -> Result<()> {
    crate::events::BuildChanged { build_id: build.id }.dispatch().await?;
    for id in domain::reviews::supersede_older(build).await? {
        crate::events::BuildChanged { build_id: id }.dispatch().await?;
    }
    let settled = domain::inherited::settle_on_approval(build).await?;
    for id in settled.into_iter().chain(domain::inherited::unsettle_on_rejection(build).await?) {
        crate::events::BuildChanged { build_id: id }.dispatch().await?;
    }
    Ok(())
}

/// A 403 unless the person may take this review action in the project: its approver lists
/// ([`domain::approvers::may_review`]).
pub(super) async fn may_review(project: &Project, user: &User, role: Role, action: &str) -> Result<()> {
    let actor = domain::approvers::Actor::Person { user_id: user.id, role };
    domain::approvers::may_review(project, actor, action).await?.map_err(|description| UiError {
        status: StatusCode::FORBIDDEN,
        kind: "forbidden",
        description,
    })
}

/// `POST …/builds/{number}/review` (members, not read-only): approve or reject the build, or some of its snapshots.
pub async fn review(
    auth: Auth<User>,
    Params((org, project, number)): Params<(String, String, i32)>,
    Body(p): Body<ReviewParams>,
) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, role) = member_project(&user, &org, &project).await?;
            need(role, Role::Member, "review builds")?;
            may_review(&project, &user, role, &p.action).await?;
            let build = build_by_number(&project, number).await?;
            // Inside the request's 30 seconds, like the MCP tools' waits.
            let build = domain::builds::wait_until_reviewable(build, crate::mcp::MAX_WAIT)
                .await?
                .map_err(UiError::bad_request)?;
            if [p.snapshot_ids.is_some(), p.only.is_some(), p.group.is_some()].iter().filter(|g| **g).count() > 1 {
                return Err(UiError::bad_request("pass one of snapshot_ids, only and group"));
            }
            let ids = match (p.snapshot_ids, p.only.as_deref(), p.group.as_deref()) {
                (_, _, Some(group)) => {
                    Some(domain::change_groups::members(build.id, group).await?.map_err(UiError::bad_request)?)
                }
                (Some(pids), _, _) => Some(
                    snaps::of_build(build.id)
                        .await?
                        .into_iter()
                        .filter(|s| pids.contains(&s.pid))
                        .map(|s| s.id)
                        .collect(),
                ),
                (None, Some(only), None) => {
                    Some(snaps::picked_by(build.id, only).await?.map_err(UiError::bad_request)?)
                }
                (None, None, None) => None,
            };
            let via = domain::reviews::Via::default();
            let reviewed = domain::review_notes::review_resolving(
                build.id,
                Some(user.id),
                &via,
                None,
                Request {
                    action: &p.action,
                    snapshot_ids: ids,
                    note: p.note.as_deref(),
                    resolve: p.resolve,
                    reason: None,
                },
            )
            .await;
            let build = reviewed?.map_err(UiError::bad_request)?;
            changed(&build).await?;
            Ok(build_summary(&build, true))
        }
        .await,
    )
}

type PageParams = Params<(String, String, i32, Uuid, i32, String)>;

/// A page action's user, project, build and snapshot, for someone who may take `action` there.
async fn page_target(
    auth: &Auth<User>,
    org: &str,
    project: &str,
    number: i32,
    pid: Uuid,
    action: &str,
) -> Result<(User, Project, Build, Snapshot)> {
    let user = required(auth).await?;
    let (_, project, role) = member_project(&user, org, project).await?;
    need(role, Role::Member, "review builds")?;
    may_review(&project, &user, role, action).await?;
    let build = build_by_number(&project, number).await?;
    let snapshot = Snapshot::query()
        .filter(Snapshot::pid.eq(pid) & Snapshot::build_id.eq(build.id))
        .first()
        .await?
        .ok_or_else(UiError::not_found)?;
    Ok((user, project, build, snapshot))
}

/// `POST …/snapshots/{pid}/pages/{position}/{action}` (members): accept a changed page as a variant, or ignore its
/// change.
pub async fn page_action(
    auth: Auth<User>,
    Params((org, project, number, pid, position, action)): PageParams,
) -> Response {
    respond(
        async {
            let (user, project, build, snapshot) = page_target(&auth, &org, &project, number, pid, &action).await?;
            // A position the snapshot doesn't have is a 404, as today; an existing page that can't take the action
            // is the action's own 400.
            let pages = domain::pages::of_many_without_text(&[&snapshot]).await?;
            if !pages.get(&snapshot.id).is_some_and(|p| p.iter().any(|p| p.position == position)) {
                return Err(UiError::not_found());
            }
            let build =
                domain::reviews::page_action(snapshot, build, project.id, position, &action, Some(user.id), None)
                    .await?
                    .map_err(UiError::bad_request)?;
            crate::events::BuildChanged { build_id: build.id }.dispatch().await?;
            Ok(build_summary(&build, true))
        }
        .await,
    )
}

/// `DELETE …/snapshots/{pid}/pages/{position}/{variant|ignore}` (whoever may take that action): the toast's Undo.
/// Removes what the action added and puts the page back to changed (`domain::page_undo`).
pub async fn undo_page_action(
    auth: Auth<User>,
    Params((org, project, number, pid, position, action)): PageParams,
) -> Response {
    respond(
        async {
            let (_, project, build, snapshot) = page_target(&auth, &org, &project, number, pid, &action).await?;
            let build = domain::page_undo::undo(snapshot, build, project.id, position, &action)
                .await?
                .map_err(UiError::bad_request)?;
            crate::events::BuildChanged { build_id: build.id }.dispatch().await?;
            Ok(build_summary(&build, true))
        }
        .await,
    )
}

/// `GET …/pulls/{number}`: everything a pull request changes, across its builds, with where review stands.
pub async fn pr_changeset(auth: Auth<User>, Params((org, project, number)): Params<(String, String, i32)>) -> Response {
    respond(
        async {
            let user = signed_in(&auth).await?;
            let viewer = viewer_project(user.as_ref(), &org, &project).await?;
            let suites = domain::changeset::changeset(&viewer.project, &domain::changeset::Target::Pr(number)).await?;
            if suites.is_empty() {
                return Err(UiError::not_found());
            }
            Ok(domain::changeset::json(&suites))
        }
        .await,
    )
}
