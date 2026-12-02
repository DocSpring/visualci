//! The hourly forge sync (sc-8900, the forge side), ported from today's `forge:sync` for GitHub: everyone with a
//! GitHub identity is rechecked through the App, so access lost without a webhook goes within the hour. People GitHub
//! can't answer for are left as they were (their memberships' `synced_at` ages) and fail the run's heartbeat,
//! `VISUALCI_FORGE_SYNC_HEARTBEAT`, as does a run that can't read the database. Self-managed GitLab instances, their
//! webhooks and the bot token's expiry come with sc-8634; rechecking repositories' visibility and closing deleted
//! branches' builds are the domain's.

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};

use super::github_app::GithubApp;
use super::webhooks::recheck;

/// What a run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Synced {
    pub people: usize,
    pub changed: usize,
    pub failed: usize,
}

/// Recheck everyone with a GitHub identity.
///
/// # Errors
/// When the database can't be read; one person GitHub can't answer for is counted in `failed` instead.
pub async fn sync_github(app: &GithubApp) -> laravel::Result<Synced> {
    let people: Vec<i64> = db::query!("SELECT DISTINCT user_id FROM identities WHERE forge = 'github' AND site = ''")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get("user_id"))
        .collect::<Result<_, _>>()?;
    let mut synced = Synced { people: people.len(), ..Synced::default() };
    for user_id in people {
        match recheck(app, user_id).await {
            Ok(n) => synced.changed += n,
            Err(e) => {
                synced.failed += 1;
                tracing::warn!(user_id, error = %e, "forge sync failed for one person");
            }
        }
    }
    Ok(synced)
}

/// The hourly run. Without the GitHub App configured there's nothing to check, and the heartbeat says so plainly.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SyncForges;

#[job]
impl SyncForges {
    async fn handle(self, app: laravel::config::Section<GithubApp>) -> laravel::Result<()> {
        if app.app_id.as_deref().is_none_or(str::is_empty) {
            return Ok(());
        }
        let result = sync_github(&app).await;
        let health = match &result {
            Err(e) => Err(e.to_string()),
            Ok(s) if s.failed > 0 => {
                Err(format!("{} of {} people couldn't be checked; see the log", s.failed, s.people))
            }
            Ok(s) => {
                tracing::info!(people = s.people, changed = s.changed, "forge sync");
                Ok(())
            }
        };
        crate::heartbeat::push("VISUALCI_FORGE_SYNC_HEARTBEAT", health).await;
        result.map(|_| ())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(SyncForges).hourly().without_overlapping();
}
