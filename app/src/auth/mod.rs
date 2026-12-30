//! Who a request acts for (owned by `visualci subdomains`, sc-8900): a [`Principal`], a person or a project token,
//! with the access checks every API, MCP and web handler uses.
//!
//! A handler takes `Principal` like any extractor. It's found, in order, from:
//! 1. the signed-in user: the session on web routes, or the OAuth token on MCP routes (behind `Authenticate::via`
//!    with oauth-provider-laravel's guard, which also names the client, see [`Client`]);
//! 2. a bearer token: a personal token (`vcu_…`) acts as its user, a project token (`vci_…`) for its project.
//!
//! Nobody found: `401`.

pub mod cigen_account;
pub mod dev_login;
pub mod device;
pub mod forgejo_hooks;
pub mod installations;
pub mod instance_sign_in;
pub mod invitations;
pub mod me;
pub mod memberships;
pub mod oauth;
pub mod orgs;
pub mod platforms;
pub mod setup;
pub mod sign_in;
pub mod staff;
pub mod steps;
pub mod tokens;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use laravel::auth::Auth;
use laravel::db;

use crate::models::{Project, ProjectToken, User, UserToken, token_hash};

/// What someone may do in a project's organization, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Sees builds and snapshots; changes nothing.
    Read,
    /// Everything a build needs: uploads, review and approval.
    Member,
    /// Also settings, projects, tokens, billing and members.
    Admin,
}

impl Role {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Member => "member",
            Self::Admin => "admin",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "read" => Some(Self::Read),
            "member" => Some(Self::Member),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    /// Why someone with `role` in an organization (`None`: not a member) can't `what`, which takes `needed`.
    #[must_use]
    pub fn refusal(role: Option<Self>, needed: Self, what: &str) -> String {
        let who = match needed {
            Self::Admin => "an admin",
            Self::Member => "a member (not read-only)",
            Self::Read => "a member",
        };
        let you = match role {
            Some(Self::Read) => return format!("read-only members can't {what}: an admin can make you a member"),
            Some(Self::Member) => "a member",
            Some(Self::Admin) => "an admin",
            None => "not a member",
        };
        format!("only {who} of the organization can {what}; you're {you}")
    }
}

/// Anything that belongs to a project: the domain's `Project` model implements it (and builds or snapshots can, by
/// their project), so the checks here don't depend on those models.
pub trait InProject {
    fn project_id(&self) -> i64;
    fn organization_id(&self) -> i64;
}

/// A project as the checks need it, for callers that only have the IDs.
#[derive(Clone, Copy, Debug)]
pub struct ProjectRef {
    pub id: i64,
    pub organization_id: i64,
}

impl InProject for ProjectRef {
    fn project_id(&self) -> i64 {
        self.id
    }
    fn organization_id(&self) -> i64 {
        self.organization_id
    }
}

/// Who a request acts for.
#[derive(Clone, Debug)]
pub enum Principal {
    /// A person: signed in, through an MCP client's OAuth token, or with a personal token.
    User { user: Box<User>, via: Via },
    /// A project token: CI, for one project.
    Project { project_id: i64, token_id: i64, token_name: String },
}

/// How a person's request reached us.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    /// The web app's session.
    Session,
    /// An MCP (or other OAuth) client they approved.
    OAuth { client_id: String },
    /// One of their personal tokens.
    Token { token_id: i64, name: String },
    /// The admin MCP endpoint (`/mcp/admin`): a staff member's OAuth token with the `admin` scope. They act as an
    /// admin of every organization there, and nowhere else ([`crate::mcp::admin`]).
    Admin { client_id: String },
}

/// What acted, for attributing a review or an upload (`reviews.source`, `client_id`, `token_name`): "Claude Code for
/// Ada", "a project token (CI)". The client's display name is looked up from `client_id` by whoever shows it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Client {
    /// `web`, `mcp`, `token` (a personal token) or `project_token`.
    pub source: &'static str,
    pub client_id: Option<String>,
    pub token_name: Option<String>,
}

impl Principal {
    /// The person, when it's one.
    #[must_use]
    pub fn user(&self) -> Option<&User> {
        match self {
            Self::User { user, .. } => Some(user),
            Self::Project { .. } => None,
        }
    }

    /// What acted.
    #[must_use]
    pub fn client(&self) -> Client {
        match self {
            Self::User { via: Via::Session, .. } => Client { source: "web", client_id: None, token_name: None },
            Self::User { via: Via::OAuth { client_id } | Via::Admin { client_id }, .. } => {
                Client { source: "mcp", client_id: Some(client_id.clone()), token_name: None }
            }
            Self::User { via: Via::Token { name, .. }, .. } => {
                Client { source: "token", client_id: None, token_name: Some(name.clone()) }
            }
            Self::Project { token_name, .. } => {
                Client { source: "project_token", client_id: None, token_name: Some(token_name.clone()) }
            }
        }
    }

    /// Their role in the project's organization, or `None` when they have none. A project token is a member of its
    /// own project and nothing else, as on today's server: CI uploads and finalizes, and an agent holding the token
    /// may review (`review` needs a member).
    ///
    /// # Errors
    /// On a database error.
    pub async fn role_in(&self, project: &impl InProject) -> laravel::Result<Option<Role>> {
        match self {
            Self::Project { project_id, .. } => Ok((*project_id == project.project_id()).then_some(Role::Member)),
            // Staff on the admin endpoint read every organization, as an admin would.
            Self::User { user, via: Via::Admin { .. } } if user.staff => Ok(Some(Role::Admin)),
            Self::User { user, .. } => {
                let (org, user_id) = (project.organization_id(), user.id);
                let role: Option<String> =
                    db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {user_id}")
                        .scalar()
                        .await?;
                Ok(role.as_deref().and_then(Role::parse))
            }
        }
    }

    /// Whether they have at least `role` in the project.
    ///
    /// # Errors
    /// On a database error.
    pub async fn can(&self, role: Role, project: &impl InProject) -> laravel::Result<bool> {
        Ok(self.role_in(project).await?.is_some_and(|r| r >= role))
    }

    /// The IDs of the projects they can see: every project of their organizations, or a project token's own.
    ///
    /// # Errors
    /// On a database error.
    pub async fn project_ids_visible(&self) -> laravel::Result<Vec<i64>> {
        match self {
            Self::Project { project_id, .. } => Ok(vec![*project_id]),
            Self::User { user, .. } => {
                let user_id = user.id;
                db::query!(
                    "SELECT p.id FROM projects p JOIN memberships m ON m.organization_id = p.organization_id \
                     WHERE m.user_id = {user_id} AND p.deleted_at IS NULL ORDER BY p.id"
                )
                .select_as::<i64>()
                .await
            }
        }
    }

    /// The principal a request's bearer token names, if it names one.
    ///
    /// # Errors
    /// On a database error.
    pub async fn from_token(token: &str) -> laravel::Result<Option<Self>> {
        let hash = token_hash(token);
        // When a token was last used, for the tokens pages: written at most once a minute per token, so a busy CI job
        // doesn't write on every request
        if token.starts_with("vci_") {
            let Some(t) = ProjectToken::first_where(ProjectToken::token_hash.eq(&hash)).await? else { return Ok(None) };
            // A deleted project's tokens stop working at once (its rows stay until the purge, for a restore).
            if Project::find_live(t.project_id).await?.is_none() {
                return Ok(None);
            }
            let id = t.id;
            db::query!(
                "UPDATE project_tokens SET last_used_at = now() WHERE id = {id} \
                 AND (last_used_at IS NULL OR last_used_at < now() - interval '1 minute')"
            )
            .update()
            .await?;
            return Ok(Some(Self::Project { project_id: t.project_id, token_id: t.id, token_name: t.name }));
        }
        if token.starts_with("vcu_") {
            let Some(t) = UserToken::first_where(UserToken::token_hash.eq(&hash)).await? else { return Ok(None) };
            let id = t.id;
            db::query!(
                "UPDATE user_tokens SET last_used_at = now() WHERE id = {id} \
                 AND (last_used_at IS NULL OR last_used_at < now() - interval '1 minute')"
            )
            .update()
            .await?;
            let Some(user) = User::find(t.user_id).await? else { return Ok(None) };
            return Ok(Some(Self::User { user: Box::new(user), via: Via::Token { token_id: t.id, name: t.name } }));
        }
        Ok(None)
    }

    /// The person an MCP client's OAuth access token (`vca_…`) acts for, when it's live for `resource` and has
    /// `scope`: `Ok(Err(refusal))` says why not (unknown, expired, for another resource, missing the scope, or its
    /// person is gone), for the endpoint's challenge.
    ///
    /// # Errors
    /// When the token store or the database can't be read.
    pub async fn from_oauth(
        token: &str,
        resource: &str,
        scope: &str,
    ) -> laravel::Result<Result<(User, String), oauth_provider::Refusal>> {
        let oauth = laravel::container::resolve::<oauth_provider_laravel::OAuth>().await?;
        let verified = match oauth.provider().verify(token, resource).await {
            Ok(Ok(verified)) => verified,
            Ok(Err(refusal)) => return Ok(Err(refusal)),
            Err(e) => return Err(laravel::Error::msg(format!("checking an OAuth access token: {e}"))),
        };
        if let Err(refusal) = verified.require(&[scope]) {
            return Ok(Err(refusal));
        }
        let Ok(pid) = verified.subject.parse::<laravel::str::Uuid>() else {
            return Ok(Err(oauth_provider::Refusal::Invalid("The token's person no longer exists.".into())));
        };
        match User::first_where(User::pid.eq(pid)).await? {
            Some(user) => Ok(Ok((user, verified.client_id))),
            None => Ok(Err(oauth_provider::Refusal::Invalid("The token's person no longer exists.".into()))),
        }
    }
}

impl laravel::auth::Authorizable for Principal {}

impl<S: Send + Sync> FromRequestParts<S> for Principal {
    type Rejection = laravel::Error;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        // The session's user, or the OAuth token's behind Authenticate::via (a route without a session or guard has
        // no user here)
        if let Ok(auth) = <Auth<User> as FromRequestParts<S>>::from_request_parts(parts, state).await
            && let Some(user) = auth.user().await?
        {
            let via = match parts.extensions.get::<oauth_provider_laravel::Grant>() {
                Some(grant) => Via::OAuth { client_id: grant.client_id().to_string() },
                None => Via::Session,
            };
            return Ok(Self::User { user: Box::new(user), via });
        }
        let bearer = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim);
        if let Some(token) = bearer
            && let Some(principal) = Self::from_token(token).await?
        {
            return Ok(principal);
        }
        Err(laravel::abort(401))
    }
}

/// `GET /api/v1/whoami`: who the request acts for, and how.
pub async fn whoami(principal: Principal) -> laravel::Result<axum::Json<serde_json::Value>> {
    let client = principal.client();
    let who = match &principal {
        Principal::User { user, .. } => serde_json::json!({ "kind": "user", "id": user.pid, "name": user.name }),
        Principal::Project { project_id, .. } => serde_json::json!({ "kind": "project", "project_id": project_id }),
    };
    Ok(axum::Json(serde_json::json!({ "principal": who, "client": client })))
}

/// The sign-in routes, on the `web` group (they need the session).
pub fn routes(route: &mut laravel::prelude::Router) {
    route.get("/login", sign_in::login_page);
    crate::billing::routes::routes(route);
    tokens::routes(route);
    invitations::routes(route);
    orgs::routes(route);
    me::routes(route);
    cigen_account::routes(route);
    oauth::routes(route);
    device::routes(route);
    staff::routes(route);
    // Anyone can start a sign-in, and each callback exchanges its code with the forge: 60 a minute per address keeps a
    // flood from becoming a flood of calls to GitHub on VisualCI's OAuth client (sc-9144)
    let sign_ins = || laravel::http::middleware::Throttle::per_minute(60).bucket("sign-in");
    // Before `/auth/{forge}`: a Forgejo repository's webhook, added with its admin's one-time authorization
    route.get("/auth/forgejo-hooks", forgejo_hooks::start).middleware(sign_ins());
    route.get("/auth/forgejo-hooks/callback", forgejo_hooks::callback).middleware(sign_ins());
    route.get("/auth/{forge}", sign_in::start).middleware(sign_ins());
    route.post("/auth/{forge}/link", sign_in::link);
    route.get("/auth/{forge}/callback", sign_in::callback).middleware(sign_ins());
    route.get("/auth/session", sign_in::session);
    route.get("/auth/providers", sign_in::providers);
    route.post("/auth/logout", sign_in::logout);
    setup::routes(route);
    installations::routes(route);
    steps::routes(route);
    crate::forge::instances::routes(route);
    // `/` is a route of its own: the static files would otherwise answer it with public/index.html before any route
    // runs, so a signed-out visitor got the page instead of the site
    route.get("/", crate::http::app_shell::app_shell);
    // Anything else on the web group is a page of the React app
    route.fallback(crate::http::app_shell::app_shell);
}
