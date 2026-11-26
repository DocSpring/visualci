//! The web app's JSON API (`/api/ui`), for signed-in users.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use super::session::CurrentUser;
use crate::{
    blobstore::BlobStore,
    models::{
        _entities::{credit_transactions, ignored_changes, organizations as org_entity, snapshot_pages, variants},
        builds, diffs, organizations, project_tokens, projects, snapshots,
    },
    settings::Settings,
    workers::github_check::{GithubCheckWorker, GithubCheckWorkerArgs},
};

fn model_error(e: ModelError) -> Error {
    match e {
        ModelError::Message(m) => Error::BadRequest(m),
        ModelError::EntityNotFound => Error::NotFound,
        ModelError::EntityAlreadyExists => Error::BadRequest("that name is taken".into()),
        other => Error::Model(other),
    }
}

/// The organization, if the user belongs to it (else 404, so slugs don't leak).
async fn member_org(ctx: &AppContext, user_id: i64, slug: &str) -> Result<(organizations::Model, String)> {
    let org = organizations::Model::find_by_slug(&ctx.db, slug).await.map_err(|_| Error::NotFound)?;
    let role = org.role_of(&ctx.db, user_id).await?.ok_or(Error::NotFound)?;
    Ok((org, role))
}

async fn member_project(
    ctx: &AppContext,
    user_id: i64,
    org: &str,
    project: &str,
) -> Result<(organizations::Model, projects::Model)> {
    let (org, _) = member_org(ctx, user_id, org).await?;
    let project = projects::Model::find_by_slugs(&ctx.db, &org.slug, project).await.map_err(|_| Error::NotFound)?;
    Ok((org, project))
}

fn valid_slug(s: &str) -> bool {
    !s.is_empty() && s.len() <= 60 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[derive(Serialize)]
struct OrgSummary {
    slug: String,
    name: String,
    role: String,
    credits_balance: i64,
}

#[debug_handler]
async fn me(CurrentUser(user): CurrentUser, State(ctx): State<AppContext>) -> Result<Response> {
    let mut orgs = Vec::new();
    for org in organizations::Model::for_user(&ctx.db, user.id).await? {
        let role = org.role_of(&ctx.db, user.id).await?.unwrap_or_default();
        orgs.push(OrgSummary { slug: org.slug, name: org.name, role, credits_balance: org.credits_balance });
    }
    format::json(serde_json::json!({
        "user": { "name": user.name, "email": user.email, "github_login": user.github_login, "avatar_url": user.avatar_url },
        "organizations": orgs,
    }))
}

#[derive(Deserialize)]
struct CreateOrg {
    slug: String,
    name: String,
}

#[debug_handler]
async fn create_org(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Json(p): Json<CreateOrg>,
) -> Result<Response> {
    if !valid_slug(&p.slug) {
        return bad_request("slugs use lowercase letters, digits and dashes");
    }
    let settings = Settings::from_context(&ctx)?;
    let org =
        organizations::Model::create_with_owner(&ctx.db, &p.slug, p.name.trim(), user.id, settings.signup_credits)
            .await
            .map_err(model_error)?;
    format::json(serde_json::json!({ "slug": org.slug }))
}

#[derive(Serialize)]
struct ProjectSummary {
    slug: String,
    name: String,
    last_build: Option<BuildSummary>,
}

#[derive(Serialize)]
struct BuildSummary {
    number: i32,
    name: String,
    branch: String,
    commit_sha: String,
    pr_number: Option<i32>,
    mode: String,
    state: String,
    review_state: String,
    conclusion: Option<String>,
    stats: builds::Stats,
    summary: Option<String>,
    created_at: String,
}

impl From<&builds::Model> for BuildSummary {
    fn from(b: &builds::Model) -> Self {
        Self {
            number: b.number,
            name: b.name.clone(),
            branch: b.branch.clone(),
            commit_sha: b.commit_sha.clone(),
            pr_number: b.pr_number,
            mode: b.mode.clone(),
            state: b.state.clone(),
            review_state: b.review_state.clone(),
            conclusion: b.conclusion.clone(),
            stats: b.stats(),
            summary: b.summary.clone(),
            created_at: b.created_at.to_rfc3339(),
        }
    }
}

#[debug_handler]
async fn show_org(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
) -> Result<Response> {
    let (org, role) = member_org(&ctx, user.id, &org).await?;
    let mut list = Vec::new();
    for p in projects::Model::for_organization(&ctx.db, org.id).await? {
        let last = builds::Model::recent(&ctx.db, p.id, 1).await?;
        list.push(ProjectSummary { slug: p.slug, name: p.name, last_build: last.first().map(BuildSummary::from) });
    }
    let transactions: Vec<serde_json::Value> = credit_transactions::Entity::find()
        .filter(credit_transactions::Column::OrganizationId.eq(org.id))
        .order_by_desc(credit_transactions::Column::Id)
        .limit(50)
        .all(&ctx.db)
        .await?
        .into_iter()
        .map(|t| serde_json::json!({ "amount": t.amount, "balance_after": t.balance_after, "kind": t.kind, "reference": t.reference, "created_at": t.created_at.to_rfc3339() }))
        .collect();
    format::json(serde_json::json!({
        "slug": org.slug, "name": org.name, "role": role, "credits_balance": org.credits_balance,
        "projects": list, "transactions": transactions,
    }))
}

#[derive(Deserialize)]
struct CreateProject {
    slug: String,
    name: String,
}

#[debug_handler]
async fn create_project(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Json(p): Json<CreateProject>,
) -> Result<Response> {
    let (org, role) = member_org(&ctx, user.id, &org).await?;
    if role == "member" {
        return unauthorized("only owners and admins can create projects");
    }
    if !valid_slug(&p.slug) {
        return bad_request("slugs use lowercase letters, digits and dashes");
    }
    let project = projects::Model::create(&ctx.db, org.id, &p.slug, p.name.trim()).await.map_err(model_error)?;
    format::json(serde_json::json!({ "slug": project.slug }))
}

#[derive(Serialize)]
struct ProjectSettings {
    slug: String,
    name: String,
    github_repo: Option<String>,
    github_installation_id: Option<i64>,
    default_branch: String,
    ci_mode: String,
    renderer: String,
    dpi: i32,
    threshold: f64,
    ignore_anti_aliasing: bool,
    ai_summaries: bool,
}

impl From<&projects::Model> for ProjectSettings {
    fn from(p: &projects::Model) -> Self {
        Self {
            slug: p.slug.clone(),
            name: p.name.clone(),
            github_repo: p.github_repo.clone(),
            github_installation_id: p.github_installation_id,
            default_branch: p.default_branch.clone(),
            ci_mode: p.ci_mode.clone(),
            renderer: p.renderer.clone(),
            dpi: p.dpi,
            threshold: p.threshold,
            ignore_anti_aliasing: p.ignore_anti_aliasing,
            ai_summaries: p.ai_summaries,
        }
    }
}

#[debug_handler]
async fn show_project(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project)): Path<(String, String)>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    let builds: Vec<BuildSummary> =
        builds::Model::recent(&ctx.db, project.id, 100).await?.iter().map(BuildSummary::from).collect();
    let tokens: Vec<serde_json::Value> = project_tokens::Model::for_project(&ctx.db, project.id)
        .await?
        .into_iter()
        .map(|t| serde_json::json!({ "id": t.id, "name": t.name, "prefix": t.token_prefix, "last_used_at": t.last_used_at.map(|d| d.to_rfc3339()), "created_at": t.created_at.to_rfc3339() }))
        .collect();
    format::json(serde_json::json!({ "project": ProjectSettings::from(&project), "builds": builds, "tokens": tokens }))
}

#[derive(Deserialize)]
struct UpdateProject {
    name: Option<String>,
    github_repo: Option<String>,
    github_installation_id: Option<i64>,
    default_branch: Option<String>,
    ci_mode: Option<String>,
    renderer: Option<String>,
    dpi: Option<i32>,
    threshold: Option<f64>,
    ignore_anti_aliasing: Option<bool>,
    ai_summaries: Option<bool>,
}

#[debug_handler]
async fn update_project(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project)): Path<(String, String)>,
    Json(p): Json<UpdateProject>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    if let Some(m) = &p.ci_mode
        && !["review", "strict", "wait"].contains(&m.as_str())
    {
        return bad_request("ci_mode must be review, strict or wait");
    }
    if let Some(r) = &p.renderer
        && !["pdfbox", "mutool"].contains(&r.as_str())
    {
        return bad_request("renderer must be pdfbox or mutool");
    }
    if p.dpi.is_some_and(|d| !(36..=600).contains(&d)) {
        return bad_request("dpi must be 36 to 600");
    }
    if p.threshold.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
        return bad_request("threshold must be between 0 and 1");
    }
    let mut a = project.into_active_model();
    if let Some(v) = p.name {
        a.name = Set(v);
    }
    if let Some(v) = p.github_repo {
        a.github_repo = Set((!v.is_empty()).then_some(v));
    }
    if let Some(v) = p.github_installation_id {
        a.github_installation_id = Set(Some(v));
    }
    if let Some(v) = p.default_branch {
        a.default_branch = Set(v);
    }
    if let Some(v) = p.ci_mode {
        a.ci_mode = Set(v);
    }
    if let Some(v) = p.renderer {
        a.renderer = Set(v);
    }
    if let Some(v) = p.dpi {
        a.dpi = Set(v);
    }
    if let Some(v) = p.threshold {
        a.threshold = Set(v);
    }
    if let Some(v) = p.ignore_anti_aliasing {
        a.ignore_anti_aliasing = Set(v);
    }
    if let Some(v) = p.ai_summaries {
        a.ai_summaries = Set(v);
    }
    let project = a.update(&ctx.db).await?;
    format::json(ProjectSettings::from(&project))
}

#[derive(Deserialize)]
struct CreateToken {
    name: String,
}

#[debug_handler]
async fn create_token(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project)): Path<(String, String)>,
    Json(p): Json<CreateToken>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    let (_, token) = project_tokens::Model::generate(&ctx.db, project.id, p.name.trim()).await?;
    format::json(serde_json::json!({ "token": token }))
}

#[debug_handler]
async fn delete_token(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, id)): Path<(String, String, i64)>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    project_tokens::Entity::delete_many()
        .filter(project_tokens::project_tokens::Column::Id.eq(id))
        .filter(project_tokens::project_tokens::Column::ProjectId.eq(project.id))
        .exec(&ctx.db)
        .await?;
    format::json(serde_json::json!({ "ok": true }))
}

#[derive(Serialize)]
struct SnapshotRow {
    id: Uuid,
    name: String,
    platform: String,
    kind: String,
    state: String,
    review: Option<String>,
    summary: Option<String>,
    error: Option<String>,
    pages: usize,
    changed_pages: usize,
    /// A thumbnail: the first changed page (else the first page).
    thumbnail_url: Option<String>,
}

#[debug_handler]
async fn show_build(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, number)): Path<(String, String, i32)>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    let store = BlobStore::from_context(&ctx)?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let base_number = match build.base_build_id {
        Some(id) => builds::Model::find_by_id(&ctx.db, id).await.ok().map(|b| b.number),
        None => None,
    };
    let mut rows = Vec::new();
    for s in snapshots::Model::for_build(&ctx.db, build.id).await? {
        let pages = snapshot_pages::Entity::find()
            .filter(snapshot_pages::Column::SnapshotId.eq(s.id))
            .order_by_asc(snapshot_pages::Column::Position)
            .all(&ctx.db)
            .await?;
        let changed: Vec<&snapshot_pages::Model> = pages.iter().filter(|p| p.state == "changed").collect();
        let thumb = changed
            .first()
            .copied()
            .or(pages.first())
            .and_then(|p| p.head_image.clone().or(p.base_image.clone()))
            .map(|sha| store.download_url(&sha));
        rows.push(SnapshotRow {
            id: s.pid,
            name: s.name,
            platform: s.platform,
            kind: s.kind,
            state: s.state,
            review: s.review,
            summary: s.summary,
            error: s.error,
            pages: pages.len(),
            changed_pages: changed.len(),
            thumbnail_url: thumb,
        });
    }
    let mut summary = serde_json::to_value(BuildSummary::from(&build)).unwrap_or_default();
    summary["base_build_number"] = serde_json::json!(base_number);
    summary["ci_mode"] = serde_json::json!(project.ci_mode);
    summary["error"] = serde_json::json!(build.error);
    format::json(serde_json::json!({ "build": summary, "snapshots": rows }))
}

#[debug_handler]
async fn show_snapshot(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, number, pid)): Path<(String, String, i32, Uuid)>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    let store = BlobStore::from_context(&ctx)?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let snapshot = snapshots::Model::find_by_pid(&ctx.db, pid).await.map_err(|_| Error::NotFound)?;
    if snapshot.build_id != build.id {
        return not_found();
    }
    let rows = snapshot_pages::Entity::find()
        .filter(snapshot_pages::Column::SnapshotId.eq(snapshot.id))
        .order_by_asc(snapshot_pages::Column::Position)
        .all(&ctx.db)
        .await?;
    let mut pages = Vec::new();
    let (mut base_texts, mut head_texts) = (Vec::new(), Vec::new());
    for row in &rows {
        if let (Some(i), Some(t)) = (row.base_index, &row.base_text) {
            base_texts.push((i, t.clone()));
        }
        if let (Some(i), Some(t)) = (row.head_index, &row.head_text) {
            head_texts.push((i, t.clone()));
        }
        let diff = match row.diff_id {
            Some(id) => diffs::Model::find_by_id(&ctx.db, id).await.ok(),
            None => None,
        };
        let text_diff = if row.state == "unchanged" {
            Vec::new()
        } else {
            visualci_core::text::page_diff(
                row.base_text.as_deref().unwrap_or(""),
                row.head_text.as_deref().unwrap_or(""),
                3,
            )
        };
        pages.push(serde_json::json!({
            "position": row.position,
            "op": row.op,
            "state": row.state,
            "head_index": row.head_index,
            "base_index": row.base_index,
            "head_url": row.head_image.as_ref().map(|s| store.download_url(s)),
            "base_url": row.base_image.as_ref().map(|s| store.download_url(s)),
            "overlay_url": diff.as_ref().and_then(|d| d.overlay_blob.as_ref()).map(|s| store.download_url(s)),
            "diff": diff.as_ref().and_then(diffs::Model::result),
            "text_diff": text_diff,
        }));
    }
    let ordered = |mut v: Vec<(i32, String)>| {
        v.sort_by_key(|(i, _)| *i);
        v.into_iter().map(|(_, t)| t).collect::<Vec<_>>()
    };
    let moved = visualci_core::text::moved_lines(&ordered(base_texts), &ordered(head_texts));
    format::json(serde_json::json!({
        "snapshot": {
            "id": snapshot.pid, "name": snapshot.name, "platform": snapshot.platform, "kind": snapshot.kind,
            "state": snapshot.state, "review": snapshot.review, "summary": snapshot.summary, "error": snapshot.error,
            "meta": snapshot.meta,
        },
        "pages": pages,
        "moved_lines": moved,
    }))
}

#[derive(Deserialize)]
struct ReviewParams {
    action: String,
    snapshot_ids: Option<Vec<Uuid>>,
}

#[debug_handler]
async fn review(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, number)): Path<(String, String, i32)>,
    Json(p): Json<ReviewParams>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let ids = match p.snapshot_ids {
        Some(pids) => {
            let all = snapshots::Model::for_build(&ctx.db, build.id).await?;
            Some(all.into_iter().filter(|s| pids.contains(&s.pid)).map(|s| s.id).collect())
        }
        None => None,
    };
    let build = build.review(&ctx.db, user.id, &p.action, ids).await.map_err(model_error)?;
    GithubCheckWorker::perform_later(&ctx, GithubCheckWorkerArgs { build_id: build.id }).await?;
    format::json(BuildSummary::from(&build))
}

/// Accept a changed page as a variant (an alternative baseline image), or ignore its change (by diff fingerprint).
#[debug_handler]
async fn page_action(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, number, pid, position, action)): Path<(String, String, i32, Uuid, i32, String)>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let snapshot = snapshots::Model::find_by_pid(&ctx.db, pid).await.map_err(|_| Error::NotFound)?;
    if snapshot.build_id != build.id {
        return not_found();
    }
    let page = snapshot_pages::Entity::find()
        .filter(snapshot_pages::Column::SnapshotId.eq(snapshot.id))
        .filter(snapshot_pages::Column::Position.eq(position))
        .one(&ctx.db)
        .await?
        .ok_or(Error::NotFound)?;
    if page.state != "changed" || page.op != "changed" {
        return bad_request("only a changed page can be accepted as a variant or ignored");
    }
    let new_state = match action.as_str() {
        "variant" => {
            let image = page.head_image.clone().ok_or_else(|| Error::BadRequest("the page has no image".into()))?;
            variants::ActiveModel {
                project_id: Set(project.id),
                name: Set(snapshot.name.clone()),
                platform: Set(snapshot.platform.clone()),
                page_index: Set(page.head_index.unwrap_or(0)),
                image: Set(image),
                created_by: Set(Some(user.id)),
                ..Default::default()
            }
            .insert(&ctx.db)
            .await?;
            "variant"
        }
        "ignore" => {
            let diff = match page.diff_id {
                Some(id) => diffs::Model::find_by_id(&ctx.db, id).await?,
                None => return bad_request("the page has no diff to ignore"),
            };
            let fingerprint =
                diff.fingerprint.ok_or_else(|| Error::BadRequest("the diff has no fingerprint".into()))?;
            ignored_changes::ActiveModel {
                project_id: Set(project.id),
                name: Set(snapshot.name.clone()),
                platform: Set(snapshot.platform.clone()),
                fingerprint: Set(fingerprint),
                created_by: Set(Some(user.id)),
                ..Default::default()
            }
            .insert(&ctx.db)
            .await?;
            "ignored"
        }
        _ => return bad_request("action must be variant or ignore"),
    };
    let mut active = page.into_active_model();
    active.state = Set(new_state.to_string());
    active.update(&ctx.db).await?;

    // The snapshot is no longer changed when none of its pages are.
    let remaining = snapshot_pages::Entity::find()
        .filter(snapshot_pages::Column::SnapshotId.eq(snapshot.id))
        .filter(snapshot_pages::Column::State.eq("changed"))
        .count(&ctx.db)
        .await?;
    if remaining == 0 && snapshot.state == "changed" {
        let ignored = snapshot_pages::Entity::find()
            .filter(snapshot_pages::Column::SnapshotId.eq(snapshot.id))
            .filter(snapshot_pages::Column::State.eq("ignored"))
            .count(&ctx.db)
            .await?;
        let mut a = snapshot.into_active_model();
        a.state = Set(if ignored > 0 { "ignored" } else { "unchanged" }.to_string());
        a.update(&ctx.db).await?;
    }
    let build = build.recount(&ctx.db).await?;
    GithubCheckWorker::perform_later(&ctx, GithubCheckWorkerArgs { build_id: build.id }).await?;
    format::json(BuildSummary::from(&build))
}

#[debug_handler]
async fn org_exists(State(ctx): State<AppContext>, Path(slug): Path<String>) -> Result<Response> {
    let exists = org_entity::Entity::find().filter(org_entity::Column::Slug.eq(slug)).one(&ctx.db).await?.is_some();
    format::json(serde_json::json!({ "exists": exists }))
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/ui")
        .add("/me", get(me))
        .add("/orgs", post(create_org))
        .add("/org-exists/{slug}", get(org_exists))
        .add("/orgs/{org}", get(show_org))
        .add("/orgs/{org}/projects", post(create_project))
        .add("/orgs/{org}/projects/{project}", get(show_project))
        .add("/orgs/{org}/projects/{project}", patch(update_project))
        .add("/orgs/{org}/projects/{project}/tokens", post(create_token))
        .add("/orgs/{org}/projects/{project}/tokens/{id}", delete(delete_token))
        .add("/orgs/{org}/projects/{project}/builds/{number}", get(show_build))
        .add("/orgs/{org}/projects/{project}/builds/{number}/review", post(review))
        .add("/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}", get(show_snapshot))
        .add(
            "/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}/pages/{position}/{action}",
            post(page_action),
        )
}
