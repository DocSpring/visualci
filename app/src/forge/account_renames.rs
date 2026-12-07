//! A renamed account the App is installed on (`installation_target`): what the webhook changes once GitHub confirms the
//! new name ([`account_renamed`]).

use laravel::db;

use super::github_app;
use super::webhooks::login;
use crate::config::GithubApp;

/// The account an installation is on was renamed from `from` to `to`: the installation's login, its linked projects'
/// URLs under the old login (any case) and the repository picker's cached names move to the new one. Links match by
/// repository ID, so this only keeps URLs, checks' paths and what people see current; the hourly sync would follow it
/// too ([`super::sync`]). Returns how many projects moved, or `None` for a stale delivery, which changes nothing.
///
/// A delivery can arrive late (the recovery job redelivers missed ones), after a newer rename: a late `acme→beta` after
/// `beta→acme` would move everything back to `beta`, and its logins can't tell it from a new rename. So GitHub is asked
/// what the account is called now (one call), and only a rename to that name is applied. Once GitHub has confirmed it,
/// the installation's login becomes GitHub's, whatever VisualCI had stored, and URLs move from both `from` and the
/// login VisualCI had: after quick renames (`acme→beta→gamma`, both delivered once GitHub says `gamma`, so the first is
/// ignored as stale) or a lost delivery, VisualCI still reads `acme` while this delivery says `beta`.
///
/// # Errors
/// When GitHub can't be asked (the delivery fails, so it's redelivered), or on a database error.
pub async fn account_renamed(
    app: &GithubApp,
    installation: &str,
    from: &str,
    to: &str,
) -> laravel::Result<Option<u64>> {
    let now = github_app::installation(app, installation).await?;
    let Some(current) = now
        .as_ref()
        .and_then(|i| i["account"]["login"].as_str())
        .filter(|c| c.eq_ignore_ascii_case(to) && login(c))
        .map(str::to_string)
    else {
        tracing::info!(installation, from, to, "a stale installation_target rename: ignored");
        return Ok(None);
    };
    let id = installation.to_string();
    let from = from.to_lowercase();
    let stored: Option<String> =
        db::query!("SELECT account_login FROM github_installations WHERE installation_id = {id}").scalar().await?;
    // The login VisualCI had, when there's a row: its URLs are under it if a delivery before this one was missed
    let old = stored.map_or_else(|| from.clone(), |l| l.to_lowercase());
    db::query!(
        "UPDATE github_installations SET account_login = {current}, updated_at = now() \
         WHERE installation_id = {id} AND account_login IS DISTINCT FROM {current}"
    )
    .update()
    .await?;
    let moved = db::query!(
        "UPDATE projects \
           SET repository_url = 'https://github.com/' || {current} || '/' || split_part(repository_url, '/', 5), \
           updated_at = now() \
         WHERE forge = 'github' AND forge_installation = {id} AND deleted_at IS NULL \
           AND split_part(repository_url, '/', 3) = 'github.com' \
           AND lower(split_part(repository_url, '/', 4)) IN ({from}, {old}) \
           AND split_part(repository_url, '/', 4) <> {current}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE user_repositories SET full_name = {current} || '/' || split_part(full_name, '/', 2) \
         WHERE installation_id = {id} AND lower(split_part(full_name, '/', 1)) IN ({from}, {old}) \
           AND split_part(full_name, '/', 1) <> {current}"
    )
    .update()
    .await?;
    Ok(Some(moved))
}
