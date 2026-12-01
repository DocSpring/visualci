//! The web app's JSON API (`/api/ui`), for signed-in users.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use super::session::CurrentUser;
use crate::{
    blobstore::BlobStore,
    models::{
        _entities::{credit_transactions, organizations as org_entity, snapshot_pages},
        builds, feedback, heard_about, organizations, project_tokens, projects, setup, snapshots, user_tokens,
    },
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
    crate::models::organizations::valid_slug(s)
}

#[derive(Serialize)]
struct OrgSummary {
    slug: String,
    name: String,
    role: String,
    usage: serde_json::Value,
}

#[debug_handler]
async fn me(CurrentUser(user): CurrentUser, State(ctx): State<AppContext>) -> Result<Response> {
    let mut orgs = Vec::new();
    for org in organizations::Model::for_user(&ctx.db, user.id).await? {
        let role = org.role_of(&ctx.db, user.id).await?.unwrap_or_default();
        let usage = org.usage(&ctx.db).await?;
        orgs.push(OrgSummary { slug: org.slug, name: org.name, role, usage });
    }
    let staff = user.is_staff(&ctx.db).await?;
    format::json(serde_json::json!({
        "user": { "name": user.name, "email": user.email, "github_login": user.github_login, "avatar_url": user.avatar_url },
        "organizations": orgs,
        "staff": staff,
        // Ask "How did you hear about VisualCI?" (once, after sign-up), with these choices.
        "heard_about_pending": user.heard_about_pending,
        "heard_about_options": heard_about::OPTIONS,
    }))
}

/// Staff only: the newest sign-ups, with how they heard about VisualCI.
#[debug_handler]
async fn staff_signups(CurrentUser(user): CurrentUser, State(ctx): State<AppContext>) -> Result<Response> {
    if !user.is_staff(&ctx.db).await? {
        return not_found();
    }
    let users = crate::models::_entities::users::Entity::find()
        .order_by_desc(crate::models::_entities::users::Column::Id)
        .limit(100)
        .all(&ctx.db)
        .await?;
    let list: Vec<serde_json::Value> = users
        .into_iter()
        .map(|u| {
            serde_json::json!({
                "name": u.name, "email": u.email, "github_login": u.github_login, "created_at": u.created_at.to_rfc3339(),
                "heard_about": heard_about::summary(u.heard_about_source.as_deref(), u.heard_about_detail.as_deref()),
            })
        })
        .collect();
    format::json(serde_json::json!({ "signups": list }))
}

/// Staff only: customers' feedback, newest first (`?before=<id>` for the next page), with who sent it.
#[debug_handler]
async fn staff_feedback(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Query(q): Query<StaffFeedbackQuery>,
) -> Result<Response> {
    if !user.is_staff(&ctx.db).await? {
        return not_found();
    }
    let rows = ctx
        .db
        .query_all_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "SELECT f.id, f.pid::TEXT AS pid, f.title, f.kind, f.description, f.impact, f.task, f.tool, f.error, \
               f.suggestion, f.session, f.channel, f.client, f.request_ids, f.agent, f.created_at, f.notified_at, \
               u.email AS user_email, u.name AS user_name, \
               CASE WHEN p.id IS NULL THEN NULL ELSE o.slug || '/' || p.slug END AS project \
             FROM feedback f LEFT JOIN users u ON u.id = f.user_id \
               LEFT JOIN projects p ON p.id = f.project_id LEFT JOIN organizations o ON o.id = p.organization_id \
             WHERE ($1::BIGINT IS NULL OR f.id < $1) ORDER BY f.id DESC LIMIT 100",
            [q.before.into()],
        ))
        .await?;
    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            let text = |k: &str| r.try_get::<Option<String>>("", k).ok().flatten();
            let json = |k: &str| r.try_get::<Option<serde_json::Value>>("", k).ok().flatten();
            let time = |k: &str| {
                r.try_get::<Option<chrono::DateTime<chrono::FixedOffset>>>("", k).ok().flatten().map(|t| t.to_rfc3339())
            };
            serde_json::json!({
                "id": r.try_get::<i64>("", "id").unwrap_or_default(),
                "pid": text("pid"), "title": text("title"), "kind": text("kind"), "description": text("description"),
                "impact": text("impact"), "task": text("task"), "tool": text("tool"), "error": text("error"),
                "suggestion": text("suggestion"), "session": text("session"), "channel": text("channel"),
                "client": text("client"), "request_ids": json("request_ids"), "agent": json("agent"),
                "user": text("user_email").map(|e| serde_json::json!({ "email": e, "name": text("user_name") })),
                "project": text("project"), "created_at": time("created_at"), "notified_at": time("notified_at"),
            })
        })
        .collect();
    format::json(serde_json::json!({ "feedback": items }))
}

#[derive(Deserialize)]
struct StaffFeedbackQuery {
    before: Option<i64>,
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
        return bad_request(
            "slugs use lowercase letters, digits and dashes, and can't be a reserved word such as account or api",
        );
    }
    let org =
        organizations::Model::create_with_owner(&ctx.db, &p.slug, p.name.trim(), user.id).await.map_err(model_error)?;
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
    environment: String,
    environment_info: serde_json::Value,
    state: String,
    review_state: String,
    conclusion: Option<String>,
    stats: builds::Stats,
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
            environment: b.environment.clone(),
            environment_info: b.environment_info.clone(),
            state: b.state.clone(),
            review_state: b.review_state.clone(),
            conclusion: b.conclusion.clone(),
            stats: b.stats(),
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
        .filter(credit_transactions::Column::Kind.is_in(["build", "render"]))
        .order_by_desc(credit_transactions::Column::Id)
        .limit(50)
        .all(&ctx.db)
        .await?
        .into_iter()
        .map(|t| serde_json::json!({ "credits": -t.amount, "kind": t.kind, "reference": t.reference, "created_at": t.created_at.to_rfc3339() }))
        .collect();
    let usage = org.usage(&ctx.db).await?;
    format::json(serde_json::json!({
        "slug": org.slug, "name": org.name, "role": role, "usage": usage,
        "subscribed": org.stripe_subscription_id.is_some(),
        "projects": list, "history": transactions,
        "setup": setup::state(&ctx.db, &org, Some(user.pid)).await?,
    }))
}

#[derive(Deserialize)]
struct SetupParams {
    dismissed: bool,
}

/// Close the setup checklist, or open it again.
#[debug_handler]
async fn update_setup(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Json(p): Json<SetupParams>,
) -> Result<Response> {
    let (org, _) = member_org(&ctx, user.id, &org).await?;
    let mut active = org.into_active_model();
    active.setup_dismissed_at = Set(p.dismissed.then(|| chrono::Utc::now().into()));
    let org = active.update(&ctx.db).await?;
    format::json(setup::state(&ctx.db, &org, Some(user.pid)).await?)
}

#[derive(Deserialize)]
struct HeardAboutParams {
    #[serde(default)]
    source: Option<serde_json::Value>,
    #[serde(default)]
    detail: Option<serde_json::Value>,
    #[serde(default)]
    skip: bool,
}

/// "How did you hear about VisualCI?": an answer, or Skip. Either way it isn't asked again. Anything we don't offer
/// is dropped, never refused.
#[debug_handler]
async fn heard_about_answer(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Json(p): Json<HeardAboutParams>,
) -> Result<Response> {
    let (source, detail) = if p.skip {
        (None, None)
    } else {
        heard_about::clean(
            p.source.as_ref().and_then(serde_json::Value::as_str),
            p.detail.as_ref().and_then(serde_json::Value::as_str),
        )
    };
    let mut active = user.into_active_model();
    active.heard_about_pending = Set(false);
    if source.is_some() {
        active.heard_about_source = Set(source);
        active.heard_about_detail = Set(detail);
    }
    active.update(&ctx.db).await?;
    format::json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct RequestParams {
    text: String,
}

/// "What do you need from VisualCI?": saved as feedback of kind `request` and emailed to the team, who reply by email.
#[debug_handler]
async fn create_request(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Json(p): Json<RequestParams>,
) -> Result<Response> {
    let text = p.text.trim();
    if text.is_empty() {
        return Err(Error::BadRequest("write what you need".into()));
    }
    let first_line = text.lines().next().unwrap_or(text);
    let mut title: String = first_line.chars().take(120).collect();
    if title.chars().count() < 3 {
        title = format!("Request: {title}");
    }
    let report = feedback::Report {
        title: Some(title),
        kind: Some("request".into()),
        description: Some(text.chars().take(4000).collect()),
        source: Some("user".into()),
        ..Default::default()
    };
    let sender = feedback::Sender {
        user_id: Some(user.id),
        project_id: None,
        account: format!("user:{}", user.id),
        channel: "web",
        client: None,
    };
    match feedback::record(&ctx.db, sender, report).await {
        Ok((row, duplicate)) => {
            if !duplicate {
                crate::workers::notify_feedback::notify_later(&ctx, row.id).await?;
            }
            format::json(serde_json::json!({ "ok": true, "email": user.email }))
        }
        Err(feedback::FeedbackError::Invalid(m) | feedback::FeedbackError::RateLimited(m)) => Err(Error::BadRequest(m)),
        Err(feedback::FeedbackError::Model(e)) => Err(e.into()),
    }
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
    if !crate::models::projects::valid_slug(&p.slug) {
        return bad_request("project slugs use lowercase letters, digits and dashes, and can't be billing");
    }
    let project = projects::Model::create(&ctx.db, org.id, &p.slug, p.name.trim()).await.map_err(model_error)?;
    format::json(serde_json::json!({ "slug": project.slug }))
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
    format::json(
        serde_json::json!({ "project": projects::Settings::from(&project), "builds": builds, "tokens": tokens }),
    )
}

#[debug_handler]
async fn update_project(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project)): Path<(String, String)>,
    Json(p): Json<projects::SettingsChange>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    let project = project.change_settings(&ctx.db, p).await.map_err(model_error)?;
    format::json(projects::Settings::from(&project))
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
    /// Screenshots: the environment whose baseline set it belongs to; `""` for documents and text (one shared set).
    environment: String,
    /// Set when it passed by exactly matching another environment's approved image ("matched local-mac").
    matched_environment: Option<String>,
    /// Set when its baseline came from a local approval: "approved locally by nathan on macbook (local-mac)".
    baseline_note: Option<String>,
    /// Text snapshots: `text`, `json` or `html`.
    format: Option<String>,
    /// Text snapshots: lines added and removed by the change.
    lines_added: Option<usize>,
    lines_removed: Option<usize>,
    state: String,
    review: Option<String>,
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
    let list = snapshots::Model::for_build(&ctx.db, build.id).await?;
    let ids: Vec<i64> = list.iter().filter_map(|s| s.baseline_id).collect();
    let notes = crate::models::baselines::local_notes(&ctx.db, &ids).await?;
    for s in list {
        let pages = snapshot_pages::Entity::find()
            .filter(snapshot_pages::Column::SnapshotId.eq(s.id))
            .order_by_asc(snapshot_pages::Column::Position)
            .all(&ctx.db)
            .await?;
        let changed: Vec<&snapshot_pages::Model> = pages.iter().filter(|p| p.state == "changed").collect();
        let thumb_sha =
            changed.first().copied().or(pages.first()).and_then(|p| p.head_image.clone().or(p.base_image.clone()));
        // None once retention deleted the image.
        let thumb = match thumb_sha {
            Some(sha) if crate::models::blobs::Model::find(&ctx.db, &sha).await?.is_some() => {
                Some(store.download_url(&sha))
            }
            _ => None,
        };
        // Text snapshots: lines added and removed, for the build's list.
        let text_stats = (s.kind == "text").then(|| {
            changed.first().map_or((0, 0), |p| {
                let d = visualci_core::text::page_diff(
                    p.base_text.as_deref().unwrap_or(""),
                    p.head_text.as_deref().unwrap_or(""),
                    0,
                );
                (d.iter().filter(|l| l.tag == "+").count(), d.iter().filter(|l| l.tag == "-").count())
            })
        });
        rows.push(SnapshotRow {
            format: s.text_format().map(|f| f.as_str().to_string()),
            lines_added: text_stats.map(|t| t.0),
            lines_removed: text_stats.map(|t| t.1),
            id: s.pid,
            name: s.name,
            platform: s.platform,
            kind: s.kind,
            environment: s.environment,
            baseline_note: s.baseline_id.and_then(|id| notes.get(&id).cloned()),
            matched_environment: s.matched_environment,
            state: s.state,
            review: s.review,
            error: s.error,
            pages: pages.len(),
            changed_pages: changed.len(),
            thumbnail_url: thumb,
        });
    }
    let mut summary = serde_json::to_value(BuildSummary::from(&build)).unwrap_or_default();
    summary["base_build_number"] = serde_json::json!(base_number);
    let settings = build.settings(&project);
    summary["ci_mode"] = serde_json::json!(settings.ci_mode());
    summary["config"] = serde_json::json!(build.config);
    summary["warnings"] = build.warnings.clone();
    summary["error"] = serde_json::json!(build.error);
    // What changed, computed from the comparison.
    summary["summary"] = serde_json::json!(crate::summary::summary_line(&ctx.db, &build).await?);
    format::json(
        serde_json::json!({ "build": summary, "snapshots": rows, "reviews": reviews_of(&ctx, build.id).await? }),
    )
}

/// A build's reviews, newest first: who, through which app and agent, what and when.
async fn reviews_of(ctx: &AppContext, build_id: i64) -> Result<Vec<serde_json::Value>> {
    use crate::models::_entities::{reviews, users};
    let rows = reviews::Entity::find()
        .filter(reviews::Column::BuildId.eq(build_id))
        .order_by_desc(reviews::Column::Id)
        .find_also_related(users::Entity)
        .all(&ctx.db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(r, u)| {
            serde_json::json!({
                "action": r.action,
                "snapshots": r.snapshot_ids.len(),
                "user": u.map(|u| serde_json::json!({ "name": u.name, "github_login": u.github_login })),
                "client": r.client_name,
                "agent": r.agent,
                "created_at": r.created_at.to_rfc3339(),
            })
        })
        .collect())
}

#[derive(Deserialize)]
struct SnapshotQuery {
    /// Unchanged lines around each change in text diffs: a number, or `all` for the whole text.
    context: Option<String>,
}

#[debug_handler]
async fn show_snapshot(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, number, pid)): Path<(String, String, i32, Uuid)>,
    Query(q): Query<SnapshotQuery>,
) -> Result<Response> {
    let (_, project) = member_project(&ctx, user.id, &org, &project).await?;
    let store = BlobStore::from_context(&ctx)?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let snapshot = snapshots::Model::find_by_pid(&ctx.db, pid).await.map_err(|_| Error::NotFound)?;
    if snapshot.build_id != build.id {
        return not_found();
    }
    let context = match q.context.as_deref() {
        Some("all") => usize::MAX / 2,
        Some(n) => n.parse().unwrap_or(snapshots::DEFAULT_CONTEXT).min(1000),
        None => snapshots::DEFAULT_CONTEXT,
    };
    let detail = snapshot.review_detail(&ctx.db, &store, context).await?;
    format::json(serde_json::json!({
        "snapshot": {
            "id": snapshot.pid, "name": snapshot.name, "platform": snapshot.platform, "kind": snapshot.kind,
            "format": snapshot.text_format().map(|f| f.as_str()),
            "state": snapshot.state, "review": snapshot.review, "error": snapshot.error,
            "meta": snapshot.meta,
            "ignore_rules": (snapshot.kind == "text").then(|| build.settings(&project).applied_rules(&snapshot)),
        },
        "pages": detail.pages,
        "moved_lines": detail.moved,
        "text": detail.text,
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
    let build = build.wait_until_reviewable(&ctx.db, std::time::Duration::from_secs(60)).await.map_err(model_error)?;
    let ids = match p.snapshot_ids {
        Some(pids) => {
            let all = snapshots::Model::for_build(&ctx.db, build.id).await?;
            Some(all.into_iter().filter(|s| pids.contains(&s.pid)).map(|s| s.id).collect())
        }
        None => None,
    };
    let build =
        build.review(&ctx.db, Some(user.id), &builds::Via::default(), &p.action, ids).await.map_err(model_error)?;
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
    let build = snapshot.page_action(&ctx.db, build, &project, position, &action, Some(user.id)).await?;
    GithubCheckWorker::perform_later(&ctx, GithubCheckWorkerArgs { build_id: build.id }).await?;
    format::json(BuildSummary::from(&build))
}

/// The signed-in user's personal access tokens (`vcu_...`), for the MCP server and scripts.
#[debug_handler]
async fn list_user_tokens(CurrentUser(user): CurrentUser, State(ctx): State<AppContext>) -> Result<Response> {
    let tokens: Vec<serde_json::Value> = user_tokens::Model::for_user(&ctx.db, user.id)
        .await?
        .into_iter()
        .map(|t| serde_json::json!({ "id": t.id, "name": t.name, "prefix": t.token_prefix, "last_used_at": t.last_used_at.map(|d| d.to_rfc3339()), "created_at": t.created_at.to_rfc3339() }))
        .collect();
    format::json(serde_json::json!({ "tokens": tokens }))
}

#[debug_handler]
async fn create_user_token(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Json(p): Json<CreateToken>,
) -> Result<Response> {
    let name = p.name.trim();
    if name.is_empty() {
        return bad_request("give the token a name");
    }
    let (_, token) = user_tokens::Model::generate(&ctx.db, user.id, name).await?;
    format::json(serde_json::json!({ "token": token }))
}

#[debug_handler]
async fn delete_user_token(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(id): Path<i64>,
) -> Result<Response> {
    user_tokens::Entity::delete_many()
        .filter(user_tokens::user_tokens::Column::Id.eq(id))
        .filter(user_tokens::user_tokens::Column::UserId.eq(user.id))
        .exec(&ctx.db)
        .await?;
    format::json(serde_json::json!({ "ok": true }))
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
        .add("/staff/feedback", get(staff_feedback))
        .add("/staff/signups", get(staff_signups))
        .add("/me/heard-about", post(heard_about_answer))
        .add("/requests", post(create_request))
        .add("/me/tokens", get(list_user_tokens))
        .add("/me/tokens", post(create_user_token))
        .add("/me/tokens/{id}", delete(delete_user_token))
        .add("/orgs", post(create_org))
        .add("/org-exists/{slug}", get(org_exists))
        .add("/orgs/{org}", get(show_org))
        .add("/orgs/{org}/setup", post(update_setup))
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
