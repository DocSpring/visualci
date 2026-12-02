//! The web app's JSON API (`/api/ui`), for signed-in users.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use super::session::CurrentUser;
use crate::{
    access,
    blobstore::BlobStore,
    models::{
        snapshot_pages,
        _entities::{credit_transactions, organizations as org_entity},
        builds, feedback, heard_about, identities, invitations,
        memberships::{self, Role},
        organizations, project_tokens, projects, setup, snapshots, user_tokens,
    },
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
async fn member_org(ctx: &AppContext, user_id: i64, slug: &str) -> Result<(organizations::Model, Role)> {
    let org = organizations::Model::find_by_slug(&ctx.db, slug).await.map_err(|_| Error::NotFound)?;
    let role = org.role_of(&ctx.db, user_id).await?.ok_or(Error::NotFound)?;
    Ok((org, role))
}

/// A 403 unless `role` is at least `needed`, saying what needs which role.
fn need(role: Role, needed: Role, what: &str) -> Result<()> {
    if role >= needed {
        return Ok(());
    }
    let who = match needed {
        Role::Admin => "an admin",
        Role::Member => "a member (not read-only)",
        Role::Read => "a member",
    };
    Err(Error::CustomError(
        axum::http::StatusCode::FORBIDDEN,
        loco_rs::controller::ErrorDetail::new("forbidden", format!("only {who} of the organization can {what}")),
    ))
}

async fn member_project(
    ctx: &AppContext,
    user_id: i64,
    org: &str,
    project: &str,
) -> Result<(organizations::Model, projects::Model, Role)> {
    let (org, role) = member_org(ctx, user_id, org).await?;
    let project = projects::Model::find_by_slugs(&ctx.db, &org.slug, project).await.map_err(|_| Error::NotFound)?;
    Ok((org, project, role))
}

/// A project to look at: a member's, with their role, or a public one (the demo), read-only for anyone else, signed
/// in or not. Anything else is a 404, so private projects stay invisible.
async fn viewer_project(
    ctx: &AppContext,
    user: Option<&crate::models::_entities::users::Model>,
    org: &str,
    project: &str,
) -> Result<Viewer> {
    let org = organizations::Model::find_by_slug(&ctx.db, org).await.map_err(|_| Error::NotFound)?;
    let project = projects::Model::find_by_slugs(&ctx.db, &org.slug, project).await.map_err(|_| Error::NotFound)?;
    let role = match user {
        Some(u) => org.role_of(&ctx.db, u.id).await?,
        None => None,
    };
    match role {
        Some(role) => Ok(Viewer { project, role, member: true }),
        None if project.public => Ok(Viewer { project, role: Role::Read, member: false }),
        None => Err(Error::NotFound),
    }
}

/// Who is looking at a project, from [`viewer_project`]: `member` is false for someone outside the organization
/// reading a public project, who gets `Role::Read` and never sees tokens, settings or where local builds ran.
struct Viewer {
    project: projects::Model,
    role: Role,
    member: bool,
}

fn valid_slug(s: &str) -> bool {
    crate::models::organizations::valid_slug(s)
}

#[derive(Serialize)]
struct OrgSummary {
    slug: String,
    name: String,
    role: Role,
    usage: serde_json::Value,
}

#[debug_handler]
async fn me(CurrentUser(user): CurrentUser, State(ctx): State<AppContext>) -> Result<Response> {
    let mut orgs = Vec::new();
    for org in organizations::Model::for_user(&ctx.db, user.id).await? {
        let role = org.role_of(&ctx.db, user.id).await?.unwrap_or(Role::Read);
        let usage = org.usage(&ctx.db).await?;
        orgs.push(OrgSummary { slug: org.slug, name: org.name, role, usage });
    }
    let staff = user.staff;
    let ids = identities::for_users(&ctx.db, &[user.id]).await?.remove(&user.id).unwrap_or_default();
    // Invitations waiting for them to accept or decline, with the organization and who invited them.
    let logins =
        identities::Entity::find().filter(identities::identities::Column::UserId.eq(user.id)).all(&ctx.db).await?;
    let mut invited = Vec::new();
    for i in invitations::Model::pending_for(&ctx.db, &user, &logins).await? {
        let Some(org) = org_entity::Entity::find_by_id(i.organization_id).one(&ctx.db).await? else { continue };
        let by = match i.invited_by {
            Some(id) => crate::models::_entities::users::Entity::find_by_id(id).one(&ctx.db).await?.map(|u| u.name),
            None => None,
        };
        invited.push(serde_json::json!({
            "id": i.pid, "organization": { "slug": org.slug, "name": org.name }, "role": i.role,
            "invited_by": by, "created_at": i.created_at.to_rfc3339(),
        }));
    }
    format::json(serde_json::json!({
        "user": {
            "name": user.name, "email": user.email, "avatar_url": user.avatar_url,
            "login": ids.first().map(|i| i.login.clone()), "identities": identities::json(&ids),
        },
        "forges": crate::forge::Forge::all(&crate::settings::Settings::from_context(&ctx)?)
            .iter().map(|f| f.kind().as_str()).collect::<Vec<_>>(),
        "organizations": orgs,
        "invitations": invited,
        "staff": staff,
        // Ask "How did you hear about VisualCI?" (once, after sign-up), with these choices.
        "heard_about_pending": user.heard_about_pending,
        // Emails people can turn off; security emails, billing problems and running out of credits always go.
        "notifications": { "low_credits": user.email_low_credits, "receipts": user.email_receipts },
        "heard_about_options": heard_about::OPTIONS,
    }))
}

/// Staff only: the newest sign-ups, with how they heard about VisualCI.
#[derive(Deserialize)]
struct NotificationParams {
    low_credits: Option<bool>,
    receipts: Option<bool>,
}

/// Turn low-credit warnings or receipt-style emails on or off for yourself.
#[debug_handler]
async fn update_notifications(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Json(p): Json<NotificationParams>,
) -> Result<Response> {
    let mut a = user.into_active_model();
    if let Some(v) = p.low_credits {
        a.email_low_credits = Set(v);
    }
    if let Some(v) = p.receipts {
        a.email_receipts = Set(v);
    }
    let user = a.update(&ctx.db).await?;
    format::json(serde_json::json!({ "low_credits": user.email_low_credits, "receipts": user.email_receipts }))
}

#[derive(Deserialize)]
struct BillingEmailParams {
    /// Empty sends billing emails to the admins again.
    billing_email: String,
}

/// Where billing emails go instead of the admins (admins).
#[debug_handler]
async fn update_billing_email(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Json(p): Json<BillingEmailParams>,
) -> Result<Response> {
    let (org, role) = member_org(&ctx, user.id, &org).await?;
    need(role, Role::Admin, "change the billing email")?;
    let email = p.billing_email.trim();
    if !email.is_empty() && !matches!(invitations::Invitee::parse(email), Ok(invitations::Invitee::Email(_))) {
        return bad_request(format!("{email:?} isn't an email address"));
    }
    let mut a = org.into_active_model();
    a.billing_email = Set((!email.is_empty()).then(|| email.to_lowercase()));
    let org = a.update(&ctx.db).await?;
    format::json(serde_json::json!({ "billing_email": org.billing_email }))
}

/// Every email template with sample data, for review (staff).
#[debug_handler]
async fn staff_emails(CurrentUser(user): CurrentUser, State(ctx): State<AppContext>) -> Result<Response> {
    if !user.staff {
        return not_found();
    }
    let settings = crate::settings::Settings::from_context(&ctx)?;
    let about = crate::notify::About { org_name: "Acme", org_slug: "acme", app_url: settings.app_url() };
    let list: Vec<serde_json::Value> = crate::notify::samples()
        .into_iter()
        .map(|(label, kind)| {
            let r = crate::notify::render(&kind, &about);
            serde_json::json!({
                "label": label, "kind": kind.name(), "subject": r.subject, "text": r.text, "html": r.html,
                "can_turn_off": kind.preference().is_some(),
            })
        })
        .collect();
    let failed = crate::notify::failed_unresolved(&ctx.db).await?;
    format::json(serde_json::json!({ "emails": list, "failed": failed }))
}

#[derive(Deserialize)]
struct ResolveEmail {
    action: crate::notify::Resolve,
}

/// Staff retry a failed email or dismiss it as handled.
#[debug_handler]
async fn staff_resolve_email(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(id): Path<i64>,
    Json(p): Json<ResolveEmail>,
) -> Result<Response> {
    if !user.staff {
        return not_found();
    }
    if !crate::notify::resolve(&ctx.db, id, p.action).await? {
        return Err(Error::NotFound);
    }
    tracing::info!(email_id = id, action = ?p.action, staff = user.id, "staff resolved a failed email");
    if p.action == crate::notify::Resolve::Retry {
        crate::notify::deliver_soon(&ctx);
    }
    format::json(serde_json::json!({ "id": id }))
}

#[debug_handler]
async fn staff_signups(CurrentUser(user): CurrentUser, State(ctx): State<AppContext>) -> Result<Response> {
    if !user.staff {
        return not_found();
    }
    let users = crate::models::_entities::users::Entity::find()
        .order_by_desc(crate::models::_entities::users::Column::Id)
        .limit(100)
        .all(&ctx.db)
        .await?;
    let ids: Vec<i64> = users.iter().map(|u| u.id).collect();
    let logins = identities::for_users(&ctx.db, &ids).await?;
    let list: Vec<serde_json::Value> = users
        .into_iter()
        .map(|u| {
            let login = logins.get(&u.id).and_then(|l| l.first()).map(|i| i.login.clone());
            serde_json::json!({
                "name": u.name, "email": u.email, "login": login, "created_at": u.created_at.to_rfc3339(),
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
    if !user.staff {
        return not_found();
    }
    let items = crate::models::feedback::for_staff(&ctx.db, q.before, 100, false).await?;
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
    if let Err(e) = organizations::may_create(&ctx.db, &user, &p.name).await? {
        return Err(Error::BadRequest(e));
    }
    let org =
        organizations::Model::create_with_admin(&ctx.db, &p.slug, p.name.trim(), user.id).await.map_err(model_error)?;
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
        Self::for_viewer(b, true)
    }
}

impl BuildSummary {
    /// The summary as `member` (someone in the organization) or anyone else looking at a public project sees it.
    fn for_viewer(b: &builds::Model, member: bool) -> Self {
        Self {
            number: b.number,
            name: b.name.clone(),
            branch: b.branch.clone(),
            commit_sha: b.commit_sha.clone(),
            pr_number: b.pr_number,
            mode: b.mode.clone(),
            environment: b.environment.clone(),
            environment_info: b.environment_info_for(member),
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
        .filter(credit_transactions::Column::Kind.is_in(["build", "render", "gallery"]))
        .order_by_desc(credit_transactions::Column::Id)
        .limit(50)
        .all(&ctx.db)
        .await?
        .into_iter()
        .map(|t| serde_json::json!({ "credits": -t.amount, "kind": t.kind, "reference": t.reference, "created_at": t.created_at.to_rfc3339() }))
        .collect();
    let usage = org.usage(&ctx.db).await?;
    let members = org.members_json(&ctx.db, role.is_admin()).await?;
    let invitations: Vec<serde_json::Value> = if role.is_admin() {
        invitations::Model::pending(&ctx.db, org.id).await?.iter().map(invitations::Model::json).collect()
    } else {
        Vec::new()
    };
    format::json(serde_json::json!({
        "slug": org.slug, "name": org.name, "role": role, "usage": usage,
        "subscribed": org.stripe_subscription_id.is_some(),
        "billing_email": if role.is_admin() { org.billing_email.clone() } else { None },
        "projects": list, "history": transactions, "usage_by_project": org.usage_by_project(&ctx.db).await?,
        "members": members, "invitations": invitations,
        "setup": setup::state(&ctx.db, &org, Some(user.pid)).await?,
        "gitlab_instances": gitlab_instances_json(&ctx, org.id).await?,
        // Self-managed GitLab needs somewhere to keep its secrets: without VISUALCI_SECRETS_KEY the section is hidden.
        "gitlab_instances_enabled": crate::settings::Settings::from_context(&ctx)?
            .secrets_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty()),
    }))
}

/// The organization's self-managed GitLab instances: where people sign in, and the callback URL its OAuth application
/// needs.
async fn gitlab_instances_json(ctx: &AppContext, organization_id: i64) -> Result<Vec<serde_json::Value>> {
    let settings = crate::settings::Settings::from_context(ctx)?;
    Ok(crate::models::gitlab_instances::for_organization(&ctx.db, organization_id)
        .await?
        .iter()
        .map(|i| {
            serde_json::json!({
                "id": i.pid, "base_url": i.base_url, "client_id": i.client_id,
                "sign_in_url": format!("/auth/gitlab-{}", i.pid),
                "callback_url": format!("{}/auth/gitlab-{}/callback", settings.app_url(), i.pid),
                "created_at": i.created_at.to_rfc3339(),
            })
        })
        .collect())
}

/// Add a self-managed GitLab instance (admins): its URL and the OAuth application made there. The application's
/// callback URL is only known afterwards, so its admin registers the instance with any callback, then edits it.
#[debug_handler]
async fn add_gitlab_instance(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Json(p): Json<crate::models::gitlab_instances::NewInstance>,
) -> Result<Response> {
    let (org, role) = member_org(&ctx, user.id, &org).await?;
    need(role, Role::Admin, "add a GitLab instance")?;
    let settings = crate::settings::Settings::from_context(&ctx)?;
    let allow_http = ctx.environment != loco_rs::environment::Environment::Production;
    crate::models::gitlab_instances::upsert(&ctx.db, &settings, org.id, &p, user.id, allow_http)
        .await
        .map_err(model_error)?;
    format::json(serde_json::json!({ "gitlab_instances": gitlab_instances_json(&ctx, org.id).await? }))
}

/// Remove a self-managed GitLab instance (admins). Its projects stay linked but stop reaching it.
#[debug_handler]
async fn remove_gitlab_instance(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, pid)): Path<(String, Uuid)>,
) -> Result<Response> {
    use crate::models::gitlab_instances::{Entity, gitlab_instances::Column};
    let (org, role) = member_org(&ctx, user.id, &org).await?;
    need(role, Role::Admin, "remove a GitLab instance")?;
    Entity::delete_many().filter(Column::OrganizationId.eq(org.id)).filter(Column::Pid.eq(pid)).exec(&ctx.db).await?;
    format::json(serde_json::json!({ "gitlab_instances": gitlab_instances_json(&ctx, org.id).await? }))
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
    let (org, role) = member_org(&ctx, user.id, &org).await?;
    need(role, Role::Admin, "change the setup checklist")?;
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
    // The answer (or Skip) is what the new-sign-up email waits for.
    crate::workers::notify_signups::notify_now(&ctx);
    format::json(serde_json::json!({ "ok": true }))
}

/// The /device page: what's asking to sign in with this user code, or 404 when there's no such pending code.
#[debug_handler]
async fn device_show(
    CurrentUser(_user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(code): Path<String>,
) -> Result<Response> {
    match crate::models::device_logins::pending(&ctx.db, &code).await? {
        Some(client) => format::json(serde_json::json!({ "client": client })),
        None => not_found(),
    }
}

#[derive(Deserialize)]
struct DeviceDecision {
    approve: bool,
}

/// Approve or deny a device sign-in: approving gives the waiting CLI a personal access token for this user.
#[debug_handler]
async fn device_decide(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(code): Path<String>,
    Json(p): Json<DeviceDecision>,
) -> Result<Response> {
    if crate::models::device_logins::decide(&ctx.db, &code, user.id, p.approve).await? {
        format::json(serde_json::json!({ "ok": true }))
    } else {
        not_found()
    }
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
    need(role, Role::Admin, "create projects")?;
    if !crate::models::projects::valid_slug(&p.slug) {
        return bad_request("project slugs use lowercase letters, digits and dashes, and can't be billing");
    }
    let project = projects::Model::create(&ctx.db, org.id, &p.slug, p.name.trim()).await.map_err(model_error)?;
    format::json(serde_json::json!({ "slug": project.slug }))
}

#[debug_handler]
async fn show_project(
    user: Option<CurrentUser>,
    State(ctx): State<AppContext>,
    Path((org, project)): Path<(String, String)>,
) -> Result<Response> {
    let user = user.map(|CurrentUser(u)| u);
    // Someone looking at a public project they don't belong to sees its builds, not its tokens.
    let Viewer { project, role, member, .. } = viewer_project(&ctx, user.as_ref(), &org, &project).await?;
    let settings = crate::settings::Settings::from_context(&ctx)?;
    let builds: Vec<BuildSummary> = builds::Model::recent(&ctx.db, project.id, 100)
        .await?
        .iter()
        .map(|b| BuildSummary::for_viewer(b, member))
        .collect();
    let tokens: Vec<serde_json::Value> = if member {
        project_tokens::Model::for_project(&ctx.db, project.id)
            .await?
            .into_iter()
            .map(|t| serde_json::json!({ "id": t.id, "name": t.name, "prefix": t.token_prefix, "last_used_at": t.last_used_at.map(|d| d.to_rfc3339()), "created_at": t.created_at.to_rfc3339() }))
            .collect()
    } else {
        Vec::new()
    };
    format::json(serde_json::json!({
        "project": projects::Settings::from(&project), "builds": builds, "tokens": tokens, "role": role,
        "member": member, "public": project.public,
        "repository_seen_in_ci": if member { project.repository_seen_in_ci(&ctx.db).await? } else { None },
        // PDF settings mean nothing to a project that has only ever had screenshots and text.
        "has_documents": project.has_documents(&ctx.db).await?,
        // A GitLab project's webhook (merge events): its URL and, for admins, its secret, to add it by hand when
        // VisualCI's bot is a Developer rather than a Maintainer.
        "gitlab_webhook": (project.forge.as_deref() == Some("gitlab")).then(|| serde_json::json!({
            "url": format!("{}/webhooks/gitlab/{}", settings.api_url(), project.pid),
            "secret": if role == Role::Admin { crate::secrets::webhook_secret(&settings, &project.pid) } else { None },
        })),
        "gallery": crate::models::gallery::public_list(&ctx.db, settings.app_url(), &org, &project).await?,
    }))
}

/// Add a GitLab project's webhook now (VisualCI's bot must be a Maintainer). Says what's missing when it can't.
#[debug_handler]
async fn add_gitlab_webhook(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project)): Path<(String, String)>,
) -> Result<Response> {
    let (_, project, role) = member_project(&ctx, user.id, &org, &project).await?;
    need(role, Role::Admin, "add the project's webhook")?;
    let settings = crate::settings::Settings::from_context(&ctx)?;
    let (project, added) = access::add_gitlab_webhook(&ctx.db, &settings, project).await?;
    if !added && project.forge_webhook_at.is_none() {
        return bad_request(
            "VisualCI can't add webhooks to this project: make @visualci (on your own GitLab, the access token) a \
             Maintainer, or add the webhook yourself with the URL and secret token shown",
        );
    }
    format::json(projects::Settings::from(&project))
}

#[debug_handler]
async fn update_project(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project)): Path<(String, String)>,
    Json(p): Json<projects::SettingsChange>,
) -> Result<Response> {
    let (_, mut project, role) = member_project(&ctx, user.id, &org, &project).await?;
    need(role, Role::Admin, "change a project's settings")?;
    let mut p = p;
    if let Some(url) = p.repository_url.take()
        && Some(url.trim()) != project.repository_url.as_deref()
    {
        project = access::link_repository(&ctx, project, &user, &url, p.forge_token.as_deref(), p.move_link).await?;
    }
    if p.gallery_enabled == Some(false) && project.gallery_enabled {
        crate::workers::gallery_purge::purge_project_later(&ctx, &project).await?;
    }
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
    let (_, project, role) = member_project(&ctx, user.id, &org, &project).await?;
    need(role, Role::Admin, "create project tokens")?;
    let (_, token) = project_tokens::Model::generate(&ctx.db, project.id, p.name.trim()).await?;
    let kind =
        crate::notify::Kind::TokenCreated { name: p.name.trim().to_string(), project: Some(project.slug.clone()) };
    crate::notify::security(&ctx.db, user.id, &kind, Some(project.organization_id)).await?;
    crate::notify::deliver_soon(&ctx);
    format::json(serde_json::json!({ "token": token }))
}

#[debug_handler]
async fn delete_token(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, id)): Path<(String, String, i64)>,
) -> Result<Response> {
    let (_, project, role) = member_project(&ctx, user.id, &org, &project).await?;
    need(role, Role::Admin, "delete project tokens")?;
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
    /// How big the change is (`snapshots::ChangeSize`): the build lists the biggest first.
    change: Option<snapshots::ChangeSize>,
    /// The same new version was already approved on another branch (a hint; it approves nothing here).
    approved_elsewhere: Option<crate::models::baselines::ApprovedElsewhere>,
    /// A thumbnail: the first changed page (else the first page).
    thumbnail_url: Option<String>,
    /// A change whose content flipped back and forth over the branch's recent builds (`flaky_in`): a hint only.
    flaky: bool,
    /// A change made only of changes a merged pull request approved (`models::matching`): a hint only.
    matches: Option<crate::models::matching::Matches>,
    /// A pull request build's change that's the default branch's own unreviewed change (`models::inherited`).
    on_main_unreviewed: bool,
}

#[debug_handler]
async fn show_build(
    user: Option<CurrentUser>,
    State(ctx): State<AppContext>,
    Path((org, project, number)): Path<(String, String, i32)>,
) -> Result<Response> {
    let user = user.map(|CurrentUser(u)| u);
    let Viewer { project, role, member, .. } = viewer_project(&ctx, user.as_ref(), &org, &project).await?;
    let store = BlobStore::from_context(&ctx)?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let base_number = match build.base_build_id {
        Some(id) => builds::Model::find_by_id(&ctx.db, id).await.ok().map(|b| b.number),
        None => None,
    };
    let mut rows = Vec::new();
    // In review order: changed snapshots with the largest change first, then added, removed and the rest.
    let mut list = snapshots::Model::for_build(&ctx.db, build.id).await?;
    let sizes = snapshots::change_sizes(&ctx.db, build.id).await?;
    snapshots::sort_for_review(&mut list, &sizes, snapshots::ReviewOrder::Change);
    let mut elsewhere = crate::models::baselines::approved_elsewhere(&ctx.db, build.id).await?;
    let ids: Vec<i64> = list.iter().filter_map(|s| s.baseline_id).collect();
    let notes = crate::models::baselines::local_notes(&ctx.db, &ids).await?;
    let flaky = snapshots::Model::flaky_in(&ctx.db, &build).await?;
    let mut matching = crate::models::matching::of_build(&ctx.db, build.id).await?;
    let inherited = crate::models::inherited::of_build(&ctx.db, &build, &project).await?;
    let mut pages_of = snapshot_pages::of_many(&ctx.db, Some(&store), &list.iter().collect::<Vec<_>>(), false).await?;
    // Each snapshot's thumbnail: the first changed page's image, else the first page's.
    let thumb_of = |pages: &[snapshot_pages::Page]| {
        let changed = pages.iter().find(|p| p.state == "changed");
        changed.or(pages.first()).and_then(|p| p.head_image.clone().or(p.base_image.clone()))
    };
    let thumbs: Vec<String> = pages_of.values().filter_map(|p| thumb_of(p)).collect();
    // Retention deletes old images: those get no thumbnail.
    let stored = crate::models::blobs::Model::existing(&ctx.db, &thumbs).await?;
    for s in list {
        let pages = pages_of.remove(&s.id).unwrap_or_default();
        let changed: Vec<&snapshot_pages::Page> = pages.iter().filter(|p| p.state == "changed").collect();
        let thumb = thumb_of(&pages).filter(|sha| stored.contains(sha)).map(|sha| store.download_url(&sha));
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
        let is_flaky = s.is_change() && flaky.contains(&(s.name.clone(), s.platform.clone()));
        rows.push(SnapshotRow {
            format: s.text_format().map(|f| f.as_str().to_string()),
            lines_added: text_stats.map(|t| t.0),
            lines_removed: text_stats.map(|t| t.1),
            id: s.pid,
            name: s.name,
            platform: s.platform,
            kind: s.kind,
            environment: s.environment,
            // It names who approved locally and on which machine: members only, like the build's environment.
            baseline_note: s.baseline_id.filter(|_| member).and_then(|id| notes.get(&id).cloned()),
            matched_environment: s.matched_environment,
            state: s.state,
            review: s.review,
            error: s.error,
            pages: pages.len(),
            changed_pages: changed.len(),
            change: sizes.get(&s.id).copied(),
            approved_elsewhere: elsewhere.remove(&s.id),
            thumbnail_url: thumb,
            flaky: is_flaky,
            matches: matching.remove(&s.id),
            on_main_unreviewed: inherited.as_ref().is_some_and(|i| i.snapshot_ids.contains(&s.id)),
        });
    }
    let mut summary = serde_json::to_value(BuildSummary::for_viewer(&build, member)).unwrap_or_default();
    summary["base_build_number"] = serde_json::json!(base_number);
    let settings = build.settings(&project);
    summary["ci_mode"] = serde_json::json!(settings.ci_mode());
    summary["config"] = serde_json::json!(build.config);
    summary["warnings"] = build.warnings.clone();
    summary["error"] = serde_json::json!(build.error);
    // What changed, computed from the comparison.
    summary["summary"] = serde_json::json!(crate::summary::summary_line(&ctx.db, &build).await?);
    summary["inherited"] = serde_json::json!(inherited.as_ref().map(crate::models::inherited::Inherited::json));
    // A large suite's groups (sc-8868): how many matched their baselines and were carried forward.
    summary["groups"] = serde_json::json!(crate::models::build_groups::summary(&ctx.db, &build).await?);
    format::json(serde_json::json!({
        "build": summary, "snapshots": rows, "reviews": reviews_of(&ctx, build.id).await?,
        // Read-only members and visitors to a public project (the demo) see no review buttons.
        "can_review": role.can_review(),
    }))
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
    let ids: Vec<i64> = rows.iter().filter_map(|(_, u)| u.as_ref().map(|u| u.id)).collect();
    let logins = identities::for_users(&ctx.db, &ids).await?;
    Ok(rows
        .into_iter()
        .map(|(r, u)| {
            serde_json::json!({
                "action": r.action,
                "snapshots": r.snapshot_ids.len(),
                "by": r.by(u.as_ref().map(|u| u.name.as_str())),
                "source": r.source,
                "note": r.note,
                "user": u.map(|u| serde_json::json!({ "name": u.name, "login": logins.get(&u.id).and_then(|l| l.first()).map(|i| i.login.clone()) })),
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
    /// `previous`: compare the new side with the previous build of the branch instead of the baseline (a view only).
    against: Option<String>,
}

#[debug_handler]
async fn show_snapshot(
    user: Option<CurrentUser>,
    State(ctx): State<AppContext>,
    Path((org, project, number, pid)): Path<(String, String, i32, Uuid)>,
    Query(q): Query<SnapshotQuery>,
) -> Result<Response> {
    let user = user.map(|CurrentUser(u)| u);
    let Viewer { project, role, .. } = viewer_project(&ctx, user.as_ref(), &org, &project).await?;
    let store = BlobStore::from_context(&ctx)?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let snapshot = snapshots::Model::find_in_build(&ctx.db, build.id, pid).await.map_err(|_| Error::NotFound)?;
    let context = match q.context.as_deref() {
        Some("all") => usize::MAX / 2,
        Some(n) => n.parse().unwrap_or(snapshots::DEFAULT_CONTEXT).min(1000),
        None => snapshots::DEFAULT_CONTEXT,
    };
    // "Compared with: Previous build": the newest earlier build of this snapshot on the branch. Review, the check and
    // credits always use the baseline; this only changes what's shown.
    let previous = snapshot.previous_on_branch(&ctx.db, &build).await?;
    let against = match (q.against.as_deref(), &previous) {
        (Some("previous"), Some((b, s))) => Some((b, s)),
        _ => None,
    };
    let detail = match against {
        Some((_, earlier)) => {
            let options = build.settings(&project).diff_options(&snapshot);
            snapshot.review_detail_against(&ctx.db, &store, earlier, options, context).await?
        }
        None => snapshot.review_detail(&ctx.db, &store, context).await?,
    };
    let previous_json = previous.as_ref().map(|(b, s)| serde_json::json!({ "build": b.number, "snapshot": s.pid }));
    format::json(serde_json::json!({
        "build_number": build.number,
        "previous": previous_json,
        "against": if against.is_some() { "previous" } else { "baseline" },
        "can_review": role.can_review(),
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
        // Comment threads on this snapshot of the build's branch, resolved ones too (the page shows them folded).
        "threads": crate::models::comments::list(&ctx.db, project.id, &build.branch, Some((&snapshot.name, &snapshot.platform)), true).await?,
    }))
}

#[derive(Deserialize)]
struct ReviewParams {
    action: String,
    snapshot_ids: Option<Vec<Uuid>>,
    /// `added` or `changed`: only the build's new, or only its changed, snapshots.
    only: Option<String>,
    /// Why: the review's note.
    note: Option<String>,
}

#[debug_handler]
async fn review(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, number)): Path<(String, String, i32)>,
    Json(p): Json<ReviewParams>,
) -> Result<Response> {
    let (_, project, role) = member_project(&ctx, user.id, &org, &project).await?;
    need(role, Role::Member, "review builds")?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let build = build.wait_until_reviewable(&ctx.db, std::time::Duration::from_secs(60)).await.map_err(model_error)?;
    let ids = match (p.snapshot_ids, p.only.as_deref()) {
        (Some(_), Some(_)) => return Err(Error::BadRequest("pass snapshot_ids or only, not both".into())),
        (Some(pids), None) => {
            let all = snapshots::Model::for_build(&ctx.db, build.id).await?;
            Some(all.into_iter().filter(|s| pids.contains(&s.pid)).map(|s| s.id).collect())
        }
        (None, Some(only)) => Some(snapshots::Model::picked_by(&ctx.db, build.id, only).await.map_err(model_error)?),
        (None, None) => None,
    };
    let build = build
        .review(&ctx.db, Some(user.id), &builds::Via::default(), &p.action, ids, p.note.as_deref())
        .await
        .map_err(model_error)?;
    crate::workers::build_changed(&ctx, build.id).await?;
    // The older pending builds this review covers stop waiting, and their checks say so.
    for id in build.supersede_older(&ctx.db).await.map_err(model_error)? {
        crate::workers::build_changed(&ctx, id).await?;
    }
    format::json(BuildSummary::from(&build))
}

/// Accept a changed page as a variant (an alternative baseline image), or ignore its change (by diff fingerprint).
#[debug_handler]
async fn page_action(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, number, pid, position, action)): Path<(String, String, i32, Uuid, i32, String)>,
) -> Result<Response> {
    let (_, project, role) = member_project(&ctx, user.id, &org, &project).await?;
    need(role, Role::Member, "review builds")?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let snapshot = snapshots::Model::find_in_build(&ctx.db, build.id, pid).await.map_err(|_| Error::NotFound)?;
    let build = snapshot.page_action(&ctx.db, build, &project, position, &action, Some(user.id)).await?;
    crate::workers::build_changed(&ctx, build.id).await?;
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
    let kind = crate::notify::Kind::TokenCreated { name: name.to_string(), project: None };
    crate::notify::security(&ctx.db, user.id, &kind, None).await?;
    crate::notify::deliver_soon(&ctx);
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

#[derive(Deserialize)]
struct InviteParams {
    /// An email address, or a GitHub login (`octocat` or `@octocat`).
    invitee: String,
    role: Role,
}

/// Invite someone by email or GitHub login (admins). They join when they next sign in with that verified email or
/// login.
#[debug_handler]
async fn invite(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(org): Path<String>,
    Json(p): Json<InviteParams>,
) -> Result<Response> {
    let (org, role) = member_org(&ctx, user.id, &org).await?;
    need(role, Role::Admin, "invite people")?;
    let invitee = invitations::Invitee::parse(&p.invitee).map_err(Error::BadRequest)?;
    if !user.staff {
        let address = invitee.address(&ctx.db).await?;
        if let Err(e) = invitations::may_send(&ctx.db, org.id, address.as_deref()).await? {
            return Err(Error::BadRequest(e));
        }
    }
    let invitation = invitations::Model::invite(&ctx.db, org.id, &invitee, p.role, user.id).await?;
    // It waits for them to accept, whether or not they have an account; they get an email either way.
    let invitation = access::for_invitee(&ctx.db, invitation, &invitee).await?;
    crate::notify::invited(&ctx, &org, &user, &invitation).await?;
    crate::notify::deliver_soon(&ctx);
    format::json(invitation.json())
}

/// Accept an invitation for the signed-in person: they join with its role. Returns the organization's slug.
#[debug_handler]
async fn accept_invitation(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let org_id = access::accept_invitation(&ctx.db, &user, pid).await?;
    let org = org_entity::Entity::find_by_id(org_id).one(&ctx.db).await?.ok_or(Error::NotFound)?;
    format::json(serde_json::json!({ "slug": org.slug }))
}

/// Decline an invitation for the signed-in person: it's withdrawn.
#[debug_handler]
async fn decline_invitation(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    access::decline_invitation(&ctx.db, &user, pid).await?;
    format::json(serde_json::json!({ "ok": true }))
}

/// Withdraw a pending invitation (admins).
#[debug_handler]
async fn delete_invitation(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, id)): Path<(String, Uuid)>,
) -> Result<Response> {
    let (org, role) = member_org(&ctx, user.id, &org).await?;
    need(role, Role::Admin, "withdraw invitations")?;
    invitations::Entity::delete_many()
        .filter(invitations::invitations::Column::Pid.eq(id))
        .filter(invitations::invitations::Column::OrganizationId.eq(org.id))
        .filter(invitations::invitations::Column::AcceptedAt.is_null())
        .exec(&ctx.db)
        .await?;
    format::json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct MemberParams {
    role: Role,
}

/// The membership of the user `pid` in an organization the caller administers. Forge-derived memberships follow the
/// forge, so they can't be changed here; an organization keeps at least one admin.
async fn managed_membership(
    ctx: &AppContext,
    caller: i64,
    org: &str,
    pid: Uuid,
) -> Result<(organizations::Model, memberships::Model)> {
    use crate::models::_entities::users;
    let (org, role) = member_org(ctx, caller, org).await?;
    need(role, Role::Admin, "manage members")?;
    let user = users::Entity::find().filter(users::Column::Pid.eq(pid)).one(&ctx.db).await?.ok_or(Error::NotFound)?;
    let membership = memberships::Entity::find()
        .filter(memberships::memberships::Column::OrganizationId.eq(org.id))
        .filter(memberships::memberships::Column::UserId.eq(user.id))
        .one(&ctx.db)
        .await?
        .ok_or(Error::NotFound)?;
    if membership.from_forge() {
        let forge = crate::forge::ForgeKind::parse(&membership.source).map_or("their forge", |f| f.label());
        return Err(Error::BadRequest(format!(
            "this access comes from {forge}: change their permission on the repository there"
        )));
    }
    Ok((org, membership))
}

async fn other_admins(ctx: &AppContext, org: &organizations::Model, except: i64) -> Result<u64> {
    Ok(memberships::Entity::find()
        .filter(memberships::memberships::Column::OrganizationId.eq(org.id))
        .filter(memberships::memberships::Column::Role.eq(Role::Admin.as_str()))
        .filter(memberships::memberships::Column::UserId.ne(except))
        .count(&ctx.db)
        .await?)
}

/// Change someone's role (admins; not forge-derived access).
#[debug_handler]
async fn update_member(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, pid)): Path<(String, Uuid)>,
    Json(p): Json<MemberParams>,
) -> Result<Response> {
    let (org, membership) = managed_membership(&ctx, user.id, &org, pid).await?;
    if p.role != Role::Admin && other_admins(&ctx, &org, membership.user_id).await? == 0 {
        return bad_request("the organization needs another admin first");
    }
    let mut a = membership.into_active_model();
    a.role = Set(p.role.as_str().to_string());
    a.update(&ctx.db).await?;
    format::json(serde_json::json!({ "members": org.members_json(&ctx.db, true).await? }))
}

/// Remove someone (admins; not forge-derived access).
#[debug_handler]
async fn delete_member(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, pid)): Path<(String, Uuid)>,
) -> Result<Response> {
    let (org, membership) = managed_membership(&ctx, user.id, &org, pid).await?;
    if other_admins(&ctx, &org, membership.user_id).await? == 0 {
        return bad_request("the organization needs another admin first");
    }
    let removed = membership.user_id;
    membership.delete(&ctx.db).await?;
    // Someone removing themselves knows already.
    if removed != user.id {
        crate::notify::member_changed(&ctx.db, org.id, removed, None).await?;
        crate::notify::deliver_soon(&ctx);
    }
    format::json(serde_json::json!({ "members": org.members_json(&ctx.db, true).await? }))
}

/// A pull request's changeset across all its builds (`models::changeset`).
#[debug_handler]
async fn pr_changeset(
    user: Option<CurrentUser>,
    State(ctx): State<AppContext>,
    Path((org, project, number)): Path<(String, String, i32)>,
) -> Result<Response> {
    let user = user.map(|CurrentUser(u)| u);
    let Viewer { project, .. } = viewer_project(&ctx, user.as_ref(), &org, &project).await?;
    let suites =
        crate::models::changeset::changeset(&ctx.db, &project, &crate::models::changeset::Target::Pr(number)).await?;
    if suites.is_empty() {
        return not_found();
    }
    format::json(crate::models::changeset::json(&suites))
}

#[derive(Deserialize)]
struct CommentParams {
    /// Reply in this thread; otherwise start one on the snapshot.
    thread: Option<Uuid>,
    page: Option<i32>,
    side: Option<String>,
    anchor: Option<crate::models::comments::Anchor>,
    body: String,
}

/// A person's comment from the web app: a new thread on a snapshot, or a reply.
#[debug_handler]
async fn post_comment(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, number, pid)): Path<(String, String, i32, Uuid)>,
    Json(p): Json<CommentParams>,
) -> Result<Response> {
    use crate::models::comments;
    let (_, project, role) = member_project(&ctx, user.id, &org, &project).await?;
    // Read-only members can't: a thread blocks approving its snapshot, and a reply reopens a resolved one.
    need(role, Role::Member, "comment")?;
    let build = builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?;
    let snapshot = snapshots::Model::find_in_build(&ctx.db, build.id, pid).await.map_err(|_| Error::NotFound)?;
    let author = comments::Author { user_id: Some(user.id), agent: None };
    match p.thread {
        Some(thread) => {
            let t = comments::thread(&ctx.db, project.id, thread).await.map_err(|_| Error::NotFound)?;
            comments::reply(&ctx.db, t, &author, &p.body).await.map_err(model_error)?;
        }
        None => {
            let place = comments::Place {
                page: p.page,
                side: p.side.unwrap_or_else(|| "head".into()),
                anchor: p.anchor.unwrap_or(comments::Anchor::Image),
            };
            comments::start(&ctx.db, &build, &snapshot, &place, &author, &p.body).await.map_err(model_error)?;
        }
    }
    format::json(serde_json::json!({
        "threads": comments::list(&ctx.db, project.id, &build.branch, Some((&snapshot.name, &snapshot.platform)), true).await?,
    }))
}

#[derive(Deserialize)]
struct EditCommentParams {
    body: String,
}

/// Edit your own comment.
#[debug_handler]
async fn edit_comment(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, id)): Path<(String, String, Uuid)>,
    Json(p): Json<EditCommentParams>,
) -> Result<Response> {
    use crate::models::comments;
    let (_, project, _) = member_project(&ctx, user.id, &org, &project).await?;
    let (c, _) = comments::comment(&ctx.db, project.id, id).await.map_err(|_| Error::NotFound)?;
    let c = comments::edit(&ctx.db, c, &comments::Author { user_id: Some(user.id), agent: None }, &p.body)
        .await
        .map_err(model_error)?;
    format::json(serde_json::json!({ "id": c.pid, "body": c.body }))
}

/// Delete your own comment (admins: anyone's).
#[debug_handler]
async fn delete_comment(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, id)): Path<(String, String, Uuid)>,
) -> Result<Response> {
    use crate::models::comments;
    let (_, project, role) = member_project(&ctx, user.id, &org, &project).await?;
    let (c, _) = comments::comment(&ctx.db, project.id, id).await.map_err(|_| Error::NotFound)?;
    let gone = comments::delete(&ctx.db, c, &comments::Author { user_id: Some(user.id), agent: None }, role.is_admin())
        .await
        .map_err(model_error)?;
    format::json(serde_json::json!({ "thread_deleted": gone }))
}

#[derive(Deserialize)]
struct ResolveParams {
    resolved: bool,
}

/// Resolve a thread, or reopen it (members; read-only members can't).
#[debug_handler]
async fn resolve_thread(
    CurrentUser(user): CurrentUser,
    State(ctx): State<AppContext>,
    Path((org, project, id)): Path<(String, String, Uuid)>,
    Json(p): Json<ResolveParams>,
) -> Result<Response> {
    use crate::models::comments;
    let (_, project, role) = member_project(&ctx, user.id, &org, &project).await?;
    need(role, Role::Member, "resolve comment threads")?;
    let t = comments::thread(&ctx.db, project.id, id).await.map_err(|_| Error::NotFound)?;
    let t = comments::resolve(&ctx.db, t, p.resolved, Some(user.id)).await?;
    format::json(serde_json::json!({ "id": t.pid, "resolved": t.resolved_at.is_some() }))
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
        .add("/invitations/{id}/accept", post(accept_invitation))
        .add("/invitations/{id}/decline", post(decline_invitation))
        .add("/staff/feedback", get(staff_feedback))
        .add("/staff/signups", get(staff_signups))
        .add("/staff/emails", get(staff_emails))
        .add("/staff/emails/{id}/resolve", post(staff_resolve_email))
        .add("/me/notifications", patch(update_notifications))
        .add("/orgs/{org}/billing-email", put(update_billing_email))
        .add("/me/heard-about", post(heard_about_answer))
        .add("/requests", post(create_request))
        .add("/device/{code}", get(device_show))
        .add("/device/{code}", post(device_decide))
        .add("/me/tokens", get(list_user_tokens))
        .add("/me/tokens", post(create_user_token))
        .add("/me/tokens/{id}", delete(delete_user_token))
        .add("/orgs", post(create_org))
        .add("/org-exists/{slug}", get(org_exists))
        .add("/orgs/{org}", get(show_org))
        .add("/orgs/{org}/setup", post(update_setup))
        .add("/orgs/{org}/invitations", post(invite))
        .add("/orgs/{org}/gitlab-instances", post(add_gitlab_instance))
        .add("/orgs/{org}/gitlab-instances/{id}", delete(remove_gitlab_instance))
        .add("/orgs/{org}/invitations/{id}", delete(delete_invitation))
        .add("/orgs/{org}/members/{pid}", patch(update_member))
        .add("/orgs/{org}/members/{pid}", delete(delete_member))
        .add("/orgs/{org}/projects", post(create_project))
        .add("/orgs/{org}/projects/{project}", get(show_project))
        .add("/orgs/{org}/projects/{project}", patch(update_project))
        .add("/orgs/{org}/projects/{project}/gitlab-webhook", post(add_gitlab_webhook))
        .add("/orgs/{org}/projects/{project}/tokens", post(create_token))
        .add("/orgs/{org}/projects/{project}/tokens/{id}", delete(delete_token))
        .add("/orgs/{org}/projects/{project}/builds/{number}", get(show_build))
        .add("/orgs/{org}/projects/{project}/pulls/{number}", get(pr_changeset))
        .add("/orgs/{org}/projects/{project}/builds/{number}/review", post(review))
        .add("/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}", get(show_snapshot))
        .add("/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}/comments", post(post_comment))
        .add("/orgs/{org}/projects/{project}/comments/{id}", patch(edit_comment))
        .add("/orgs/{org}/projects/{project}/comments/{id}", delete(delete_comment))
        .add("/orgs/{org}/projects/{project}/threads/{id}/resolve", post(resolve_thread))
        .add(
            "/orgs/{org}/projects/{project}/builds/{number}/snapshots/{pid}/pages/{position}/{action}",
            post(page_action),
        )
}
