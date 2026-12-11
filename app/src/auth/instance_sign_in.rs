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

/// What a forge's callback brought back.
pub enum Reply {
    /// The person's profile.
    User(Box<social::User>),
    /// They cancelled at the forge.
    Cancelled,
    /// It doesn't match a sign-in this session started: its state was used already (a second click on the forge's
    /// Authorize, a reload) or is gone. [`restart`] starts a new one.
    Stale,
}

/// Back from the instance: the person's profile, or why there's none.
///
/// # Errors
/// The instance refusing the code; connection errors.
pub async fn profile(instance: &Instance, forge: &str, session: &Session, q: &CallbackQuery) -> laravel::Result<Reply> {
    let login: Option<Login> = session.pull(LOGIN);
    if q.error.is_some() {
        return Ok(Reply::Cancelled);
    }
    let login =
        login.filter(|l| l.forge == forge && !l.state.is_empty() && q.state.as_deref() == Some(l.state.as_str()));
    let (Some(login), Some(code)) = (login, q.code.as_deref()) else { return Ok(Reply::Stale) };
    Ok(Reply::User(Box::new(instances::profile(instance, code, &login.verifier).await?)))
}

const RESTARTED: &str = "auth.restarted";

/// Where a stale callback ([`Reply::Stale`]) goes: the sign-in, started again, back to `return_to`. Only once in a row:
/// a second (a browser that drops the session cookie) gets the error, so it can't loop.
///
/// # Errors
/// 403 on the second stale callback in a row.
pub fn restart(session: &Session, forge: &str, return_to: Option<&str>) -> laravel::Result<String> {
    if session.pull::<bool>(RESTARTED).unwrap_or(false) {
        return Err(laravel::abort_with(403, "This sign-in expired. Please sign in again."));
    }
    session.put(RESTARTED, true);
    Ok(match return_to {
        Some(to) => format!(
            "/auth/{forge}?return_to={}",
            url::form_urlencoded::byte_serialize(to.as_bytes()).collect::<String>()
        ),
        None => format!("/auth/{forge}"),
    })
}

/// A sign-in finished: a later stale callback restarts again.
pub fn finished(session: &Session) {
    let _: Option<bool> = session.pull(RESTARTED);
}
