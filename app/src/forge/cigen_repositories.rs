//! What cigen's pass-record store (`domain::cigen_store`) needs to know about a GitHub repository: its default branch
//! (a push there writes trusted passes) and whether it's public (a lookup with no token may read its trusted passes).
//!
//! Asked of GitHub by the repository's id, always with an installation token, never unauthenticated (60 calls an hour
//! for a whole address):
//!
//! - the owner's own installation of our App, when the owner has one;
//! - otherwise the installation named in [`Settings::installation`] (ours), which can read any public repository.
//!
//! An answer is remembered for an hour, a repository GitHub didn't show for five minutes. Anything not known (no
//! installation, GitHub failing, an owner that doesn't match the token's) is `None`: every run then gets its ref's
//! scope and a tokenless lookup finds nothing, which skips less but is safe.

use laravel::db;
use serde_json::Value;

use crate::config::GithubApp;
use crate::forge::github_app;

/// A repository as the store sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub owner_id: i64,
    pub default_branch: Option<String>,
    pub public: bool,
}

/// The installation that reads public repositories whose owners haven't installed the App.
#[derive(Clone, envschema::Settings)]
#[settings(title = "cigen's pass-record store: GitHub")]
pub struct Settings {
    /// The id of one of the App's installations (VisualCI's own organization's), used to read a public repository's
    /// default branch and visibility when its owner hasn't installed the App. Empty: such repositories get no trusted
    /// scope.
    #[env("VISUALCI_CIGEN_INSTALLATION", default = "")]
    pub installation: String,
}

const REMEMBER_SECONDS: i64 = 3600;
const REMEMBER_MISSING_SECONDS: i64 = 300;

/// The repository `repository_id`, owned by `owner_id` when the caller's token says so (`None` for a tokenless lookup:
/// any owner).
///
/// # Errors
/// On a cache error. GitHub's failures are logged and give `None`.
pub async fn find(
    app: &GithubApp,
    settings: &Settings,
    repository_id: i64,
    owner_id: Option<i64>,
) -> laravel::Result<Option<Repository>> {
    use laravel::time::ToSpan;
    if !github_app::configured(app) {
        return Ok(None);
    }
    let key = format!("cigen-repository:{repository_id}");
    let found = match laravel::cache::get::<String>(&key).await? {
        Some(text) => serde_json::from_str::<Value>(&text).ok().and_then(|v| read(&v)),
        None => {
            let answer = ask(app, settings, repository_id, owner_id).await;
            let seconds = if answer.is_some() { REMEMBER_SECONDS } else { REMEMBER_MISSING_SECONDS };
            let text = answer.as_ref().map_or_else(|| "null".into(), |v| v.to_string());
            laravel::cache::put(&key, text, seconds.seconds()).await?;
            answer.as_ref().and_then(read)
        }
    };
    Ok(found.filter(|r| owner_id.is_none_or(|o| o == r.owner_id)))
}

/// GitHub's answer for the repository, through the owner's installation or ours; `None` when neither sees it or GitHub
/// fails.
async fn ask(app: &GithubApp, settings: &Settings, repository_id: i64, owner_id: Option<i64>) -> Option<Value> {
    let path = format!("/repositories/{repository_id}");
    let own = match owner_id {
        Some(owner) => {
            let owner = owner.to_string();
            db::query!(
                "SELECT installation_id FROM github_installations WHERE account_id = {owner} AND suspended_at IS NULL \
                 ORDER BY id DESC LIMIT 1"
            )
            .scalar::<String>()
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "cigen store: couldn't read the owner's installation");
                None
            })
        }
        None => None,
    };
    let ours = Some(settings.installation.clone()).filter(|i| !i.is_empty());
    for installation in [own, ours].into_iter().flatten() {
        let answer = match github_app::installation_token(app, &installation).await {
            Ok(token) => github_app::get(&token, &path).await,
            Err(e) => Err(e),
        };
        match answer {
            Ok(Some(repository)) => return Some(repository),
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, repository_id, installation, "cigen store: GitHub didn't answer"),
        }
    }
    None
}

fn read(repository: &Value) -> Option<Repository> {
    Some(Repository {
        owner_id: repository["owner"]["id"].as_i64()?,
        default_branch: repository["default_branch"].as_str().filter(|b| !b.is_empty()).map(String::from),
        public: repository["private"] == Value::Bool(false)
            && repository["visibility"].as_str().is_none_or(|v| v == "public"),
    })
}
