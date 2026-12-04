//! What a GitHub sign-in can reach, listed right after it by a queued job (4 Dec 2026: listing it in the callback,
//! one GitHub call at a time, took 6.3 s before the person reached the app).
//!
//! The callback only finds the person, signs them in, keeps their GitHub token for a while
//! (`github::remember_user_token`) and asks for the listing ([`request`]). [`SyncGithubAccess`] then lists, with that
//! token, the App's installations they can reach and their repositories through each (up to the caps in `github`),
//! records them for the setup page and the repository picker, and fires `SignedIn` so their memberships follow. What
//! an earlier sign-in listed stays until then, so someone signing in again sees it at once.
//!
//! [`state`] says how it's going: the picker shows their repositories loading, and `/github/setup` waits for it before
//! checking the installation is theirs. A listing that failed, or didn't finish within [`WAIT_SECONDS`], says so, and
//! they try again ([`request`] once more, or a new sign-in when their token has expired).

use laravel::db;
use laravel::queue::{Queueable, job};
use serde::Serialize;

use super::ForgeKind;

/// How long a listing that hasn't finished counts as coming: past it (the queue stopped, or the job died) pages say it
/// failed, and `/status` says how long the oldest has waited.
pub const WAIT_SECONDS: i64 = 90;

/// How the listing a person's last GitHub sign-in asked for is going.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Listed (or never asked for: a GitLab account, a session from before).
    Done,
    Syncing,
    /// Their GitHub token from signing in has expired: a new sign-in lists it.
    SignInAgain,
    /// GitHub failed or the listing didn't finish: they try again.
    Failed,
}

impl State {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Syncing => "syncing",
            Self::SignInAgain => "sign_in_again",
            Self::Failed => "failed",
        }
    }
}

#[derive(Queueable)]
pub struct SyncGithubAccess {
    pub user_id: i64,
}

/// Ask for a listing of what the person's GitHub sign-in can reach.
///
/// # Errors
/// On a database or queue error.
pub async fn request(user_id: i64) -> laravel::Result<()> {
    db::query!(
        "UPDATE users SET github_sync_requested_at = clock_timestamp(), github_sync_error = NULL WHERE id = {user_id}"
    )
    .update()
    .await?;
    SyncGithubAccess { user_id }.dispatch().await?;
    Ok(())
}

/// How the listing the person's last GitHub sign-in asked for is going.
///
/// # Errors
/// On a database error.
pub async fn state(user_id: i64) -> laravel::Result<State> {
    let row = db::query!(
        "SELECT github_sync_error AS error, \
           (github_sync_requested_at IS NOT NULL \
             AND (github_synced_at IS NULL OR github_synced_at < github_sync_requested_at)) AS waiting, \
           github_sync_requested_at < now() - make_interval(secs => {WAIT_SECONDS}) AS overdue \
         FROM users WHERE id = {user_id}"
    )
    .select_one()
    .await?;
    let Some(row) = row else { return Ok(State::Done) };
    let waiting: Option<bool> = row.try_get("waiting")?;
    if waiting == Some(true) {
        let overdue: Option<bool> = row.try_get("overdue")?;
        return Ok(if overdue == Some(true) { State::Failed } else { State::Syncing });
    }
    Ok(match row.try_get::<Option<String>>("error")?.as_deref() {
        None => State::Done,
        Some(SIGN_IN_AGAIN) => State::SignInAgain,
        Some(_) => State::Failed,
    })
}

/// `github_sync_error` when their token from signing in has expired.
const SIGN_IN_AGAIN: &str = "sign_in_again";

/// On the `sign-in` queue, which workers take first and one worker takes alone (`queue:work --queue=sign-in`), so a
/// backlog of builds never holds a sign-in up. Tried once: the person tries again from the page that waits for it.
#[job(queue = "sign-in", tries = 1)]
impl SyncGithubAccess {
    async fn handle(self) -> laravel::Result<()> {
        let user_id = self.user_id;
        // The request this run answers: a sign-in after it asks again, and keeps waiting for its own run
        let requested: Option<String> =
            db::query!("SELECT github_sync_requested_at::text FROM users WHERE id = {user_id}").scalar().await?;
        let result = super::calls::in_job("SyncGithubAccess", sync(user_id)).await;
        let error = match &result {
            Ok(()) => None,
            Err(Expired) => Some(SIGN_IN_AGAIN.to_string()),
            Err(Failed(e)) => {
                tracing::error!(user_id, error = %e, "couldn't list what a GitHub sign-in can reach");
                Some(e.to_string())
            }
        };
        db::query!(
            "UPDATE users SET github_synced_at = COALESCE({requested}::timestamptz, clock_timestamp()), \
               github_sync_error = {error} \
             WHERE id = {user_id} AND (github_synced_at IS NULL \
               OR github_synced_at <= COALESCE({requested}::timestamptz, clock_timestamp()))"
        )
        .update()
        .await?;
        // A failure is the person's to retry (the page says so), not the queue's
        Ok(())
    }
}

enum SyncError {
    Expired,
    Failed(laravel::Error),
}
use SyncError::{Expired, Failed};

impl From<laravel::Error> for SyncError {
    fn from(e: laravel::Error) -> Self {
        Failed(e)
    }
}

/// List what the person can reach with the token from their sign-in, record it, and let their memberships follow.
async fn sync(user_id: i64) -> Result<(), SyncError> {
    let Some(token) = super::github::user_token(user_id).await else { return Err(Expired) };
    let reach = super::github::reachable(&token).await?;
    super::installations::remember(user_id, &reach.installations, &reach.reachable).await?;
    super::installations::remember_listings(user_id, &reach.listings).await?;
    crate::auth::sign_in::SignedIn {
        user_id,
        forge: ForgeKind::Github,
        site: String::new(),
        repositories: reach.repositories,
    }
    .dispatch()
    .await?;
    Ok(())
}
