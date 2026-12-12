//! A link a sync or a forge's webhook found lost (sc-11971): the project is unlinked, and its page says why with the
//! fix (`projects.link_lost`) until it's linked again.

use laravel::db;

/// Why a project was unlinked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lost {
    /// The forge's app, VisualCI's bot or the project's token can't reach the repository any more.
    Reach,
    /// The person who linked it doesn't maintain the repository any more.
    Linker,
    /// VisualCI's GitHub App was uninstalled from the repository's account.
    Uninstalled,
    /// VisualCI's GitHub App was suspended on the repository's account.
    Suspended,
}

/// Unlink a project a sync found it can't keep, and say why on its page ([`say_lost`]).
///
/// # Errors
/// On a database error.
pub async fn unlink_lost(id: i64, why: Lost) -> laravel::Result<()> {
    let said = message_for(id, why).await?;
    super::sync::unlink(id).await?;
    record(id, said).await
}

/// Say on a project's page why its link went, with the fix (`projects.link_lost`), until it's linked again. One that
/// VisualCI's GitLab bot lost waits for the bot again (`gitlab_pending_url`), so "Check again" links it once the bot
/// is back.
///
/// # Errors
/// On a database error.
pub async fn say_lost(id: i64, why: Lost) -> laravel::Result<()> {
    let said = message_for(id, why).await?;
    record(id, said).await
}

/// The line for a project's page, and the GitLab project it waits on the bot for: read before it's unlinked, while
/// it still says how it was linked.
async fn message_for(id: i64, why: Lost) -> laravel::Result<Option<(String, Option<String>)>> {
    let row = db::query!(
        "SELECT p.forge, p.repository_url, p.forge_installation, u.name AS linker FROM projects p \
         LEFT JOIN users u ON u.id = p.linked_by WHERE p.id = {id}"
    )
    .select_one()
    .await?;
    let Some(row) = row else { return Ok(None) };
    let (forge, url, installation, linker): (Option<String>, Option<String>, Option<String>, Option<String>) = (
        row.try_get("forge")?,
        row.try_get("repository_url")?,
        row.try_get("forge_installation")?,
        row.try_get("linker")?,
    );
    let config = laravel::config();
    let bots = (
        config.get::<crate::config::Gitlab>().map(|g| g.bot_username.clone()).unwrap_or_default(),
        config.get::<crate::config::Forgejo>().map(|f| f.bot_username.clone()).unwrap_or_default(),
    );
    let lost = lost_message(forge.as_deref(), url.as_deref(), installation.as_deref(), linker.as_deref(), why, &bots);
    let bot = forge.as_deref() == Some("gitlab") && installation.as_deref() == Some(super::gitlab::BOT);
    Ok(Some((lost, url.filter(|_| why == Lost::Reach && bot))))
}

async fn record(id: i64, said: Option<(String, Option<String>)>) -> laravel::Result<()> {
    let Some((lost, waits)) = said else { return Ok(()) };
    db::query!(
        "UPDATE projects SET link_lost = {lost}, gitlab_pending_url = COALESCE({waits}, gitlab_pending_url) WHERE id = {id}"
    )
    .update()
    .await?;
    Ok(())
}

/// What a project's page says when its link went, in the reader's words with the fix. `bots` are VisualCI's
/// GitLab and Forgejo bots' usernames.
#[must_use]
pub fn lost_message(
    forge: Option<&str>,
    url: Option<&str>,
    installation: Option<&str>,
    linker: Option<&str>,
    why: Lost,
    bots: &(String, String),
) -> String {
    let path = url
        .and_then(|u| u.split_once("://").map(|(_, rest)| rest))
        .and_then(|rest| rest.split_once('/').map(|(_, path)| path))
        .unwrap_or("its repository");
    let owner = path.split('/').next().unwrap_or(path);
    let token = installation == Some(super::gitlab_access::TOKEN);
    match (why, forge) {
        (Lost::Linker, _) => format!(
            "{} doesn't maintain {path} any more. Someone who does can relink it in Settings.",
            linker.unwrap_or("The person who linked it")
        ),
        (Lost::Reach, _) if token => {
            format!("The access token for {path} can't reach it any more. Paste a new one in Settings.")
        }
        (Lost::Reach, Some("gitlab")) => {
            format!("VisualCI's bot can't reach {path} any more. Invite @{} to it as a Developer.", bots.0)
        }
        (Lost::Reach, Some("forgejo")) => format!(
            "VisualCI's bot can't write to {path} any more. Add @{} to it as a collaborator with Write access, then relink \
             it in Settings.",
            bots.1
        ),
        (Lost::Uninstalled, _) => {
            format!("VisualCI's GitHub App was uninstalled from {owner}. Install it again on GitHub.")
        }
        (Lost::Suspended, _) => {
            format!("VisualCI's GitHub App is suspended on {owner}. Unsuspend it in {owner}'s settings on GitHub.")
        }
        (Lost::Reach, _) => {
            format!(
                "VisualCI's GitHub App can't see {path} any more. Add the repository to the app's installation on GitHub."
            )
        }
    }
}
