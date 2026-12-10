//! Signing in, or linking an account, at an organization's self-managed GitLab (`/auth/gitlab-<instance id>`,
//! `forge::instances`): social login's providers are fixed at boot, so this runs the OAuth code flow with PKCE itself.
//! The session holds the sign-in's forge name, state and verifier between going there and coming back, so a state
//! handed to one instance can't finish a sign-in at another.

use laravel::auth::social;
use laravel::session::Session;

use crate::forge::instances::{self, Instance};

const LOGIN: &str = "auth.instance";

#[derive(serde::Serialize, serde::Deserialize)]
struct Login {
    forge: String,
    state: String,
    verifier: String,
}

#[laravel::query]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// Off to the instance: its authorization URL, with the sign-in remembered in the session.
pub fn redirect(instance: &Instance, forge: &str, session: &Session) -> String {
    let login = Login { forge: forge.to_string(), state: laravel::str::random(40), verifier: laravel::str::random(64) };
    let url = instances::authorize_url(instance, &login.state, &login.verifier);
    session.put(LOGIN, login);
    url
}

/// Back from the instance: the person's profile, or `None` when they cancelled there.
///
/// # Errors
/// 400 when the session holds no sign-in for this instance with this state (expired, or another instance's); the
/// instance refusing the code; connection errors.
pub async fn profile(
    instance: &Instance,
    forge: &str,
    session: &Session,
    q: &CallbackQuery,
) -> laravel::Result<Option<social::User>> {
    let login: Option<Login> = session.pull(LOGIN);
    if q.error.is_some() {
        return Ok(None);
    }
    let expired = || laravel::abort_with(400, "sign-in expired; try again");
    let login = login
        .filter(|l| l.forge == forge && !l.state.is_empty() && q.state.as_deref() == Some(l.state.as_str()))
        .ok_or_else(expired)?;
    let code = q.code.as_deref().ok_or_else(expired)?;
    Ok(Some(instances::profile(instance, code, &login.verifier).await?))
}
