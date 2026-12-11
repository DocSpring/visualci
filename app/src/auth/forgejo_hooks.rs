//! Adding a Forgejo repository's webhook with one click (sc-8518). Forgejo lets only a repository's admins add a
//! hook, and VisualCI's bot on Codeberg is a collaborator with Write access, so the admin lends VisualCI their own
//! permission once: `GET /auth/forgejo-hooks?org=…&project=…` sends them to authorize "VisualCI webhook setup", a
//! second OAuth application whose only scope is `write:repository` ([`crate::forge::forgejo::HOOKS_PROVIDER`]).
//! Its token adds the hook and is never stored; the sign-in's own grant, whose refresh token VisualCI keeps, stays
//! read-only.
//!
//! VisualCI tries its own access first (a bot made an admin, or an organization's token whose user is one), and only
//! asks when that's refused. Either way the person lands back on the project's settings with `?hook=` saying how it
//! went: `added`, `not-admin` (the token's user isn't an admin of the repository), or `failed`.

use laravel::auth::Auth;
use laravel::auth::social::{self, Provider};
use laravel::prelude::*;
use laravel::session::Session;

use crate::forge::{forgejo, forgejo_access, forgejo_webhook};
use crate::models::{Project, User};

const PENDING: &str = "auth.forgejo_hook";

#[derive(serde::Serialize, serde::Deserialize)]
struct Pending {
    org: String,
    project: String,
}

#[laravel::query]
pub struct HookQuery {
    org: String,
    project: String,
}

/// Where the project's settings are, with how it went.
fn back(org: &str, project: &str, hook: &str) -> Redirect {
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    Redirect::to(format!("/{}/{}?tab=settings&hook={hook}", enc(org), enc(project)))
}

/// The project, when `auth`'s user is an admin of it and it's linked to Forgejo.
async fn admin_project(auth: &Auth<User>, org: &str, project: &str) -> Option<Project> {
    let found = crate::http::ui::projects::as_admin(auth, org, project, "set up a project's webhook").await.ok()?;
    Some(found.1).filter(|p| p.forge.as_deref() == Some("forgejo"))
}

/// What adding the hook came to, as `?hook=`.
fn outcome(added: laravel::Result<Result<(), u16>>, project_id: i64) -> &'static str {
    match added {
        Ok(Ok(())) => "added",
        Ok(Err(401 | 403)) => "not-admin",
        Ok(Err(status)) => {
            tracing::warn!(project_id, status, "Forgejo refused to add a webhook");
            "failed"
        }
        Err(e) => {
            tracing::warn!(project_id, error = %e, "adding a Forgejo webhook failed");
            "failed"
        }
    }
}

/// `GET /auth/forgejo-hooks?org=…&project=…` (the project's admins).
pub async fn start(auth: Auth<User>, Query(q): Query<HookQuery>, session: Session) -> laravel::Result<Redirect> {
    let Some(project) = admin_project(&auth, &q.org, &q.project).await else {
        return Ok(back(&q.org, &q.project, "failed"));
    };
    let Some(access) = forgejo_access::access(&project) else { return Ok(back(&q.org, &q.project, "failed")) };
    // VisualCI's own access first: an admin bot or token needs no one's permission
    let ours = forgejo_webhook::add_hook(&project, &access.base, &access.token).await;
    let refused = matches!(ours, Ok(Err(401 | 403)));
    if !refused || !access.bot || !hooks_app_configured() {
        return Ok(back(&q.org, &q.project, outcome(ours, project.id)));
    }
    session.put(PENDING, Pending { org: q.org, project: q.project });
    social::redirect(Provider::from(forgejo::HOOKS_PROVIDER))
}

/// `GET /auth/forgejo-hooks/callback`: back from authorizing the webhook application.
pub async fn callback(auth: Auth<User>, session: Session) -> laravel::Result<Redirect> {
    let Some(pending) = session.pull::<Pending>(PENDING) else { return Ok(Redirect::to("/")) };
    let (org, project) = (pending.org, pending.project);
    let token = match social::user(Provider::from(forgejo::HOOKS_PROVIDER)).await {
        Ok(user) => user.token.access,
        Err(social::Error::Denied) => return Ok(back(&org, &project, "cancelled")),
        Err(e) => {
            tracing::warn!(error = %e, "the Forgejo webhook authorization failed");
            return Ok(back(&org, &project, "failed"));
        }
    };
    // Checked again: they could have lost their admin role while they were away
    let Some(linked) = admin_project(&auth, &org, &project).await else { return Ok(back(&org, &project, "failed")) };
    let Some(access) = forgejo_access::access(&linked) else { return Ok(back(&org, &project, "failed")) };
    let added = forgejo_webhook::add_hook(&linked, &access.base, &token).await;
    Ok(back(&org, &project, outcome(added, linked.id)))
}

/// Whether the webhook application's ID and secret are set (`FORGEJO_HOOKS_CLIENT_ID`, `FORGEJO_HOOKS_CLIENT_SECRET`).
#[must_use]
pub fn hooks_app_configured() -> bool {
    laravel::config()
        .get::<laravel::config::social::Social>()
        .is_some_and(|s| s.client(forgejo::HOOKS_PROVIDER).is_some())
}
