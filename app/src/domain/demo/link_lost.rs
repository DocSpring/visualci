//! Links a sync lost (sc-11971): Annie, admin of Relay, an organization of her own so no other shot changes. Its
//! `beacon` (GitHub) lost the App, `probe` (GitLab) lost VisualCI's bot and waits for it again, and `signal`
//! (Codeberg) lost the bot. Each page says why with a link to the fix (`app/project/link-lost/*`): the App, still
//! installed on Relay's account (installation 4), or the repository's collaborators. Each settings page offers to link
//! it again (`app/project/settings/link-lost/*`).

use laravel::db;
use laravel::model::create;

use super::{seed_org, seed_project};
use crate::forge::link_lost::{Lost, lost_message};
use crate::models::User;

pub(super) async fn seed() -> laravel::Result<()> {
    let annie =
        create!(User { pid: laravel::str::uuid7(), name: "Annie Easley", email: "annie@example.com", staff: false })
            .await?;
    let id = annie.id;
    db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {id}").update().await?;
    let relay = seed_org("relay", "Relay", id).await?;
    // The GitHub App is still installed on Relay's account, so beacon's fix links to the installation's settings
    let relay_id = relay.id;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id) \
         VALUES ('4', '5006', 'relay', 'Organization', {relay_id})"
    )
    .insert()
    .await?;
    let bots = ("visualci".to_string(), "visualci".to_string());
    for (slug, name, forge, url) in [
        ("beacon", "Beacon", "github", "https://github.com/relay/beacon"),
        ("probe", "Probe", "gitlab", "https://gitlab.com/relay/probe"),
        ("signal", "Signal", "forgejo", "https://codeberg.org/relay/signal"),
    ] {
        let project = seed_project(&relay, slug, name).await?;
        let (project_id, installation) = (project.id, if forge == "github" { None } else { Some("bot") });
        let lost = lost_message(Some(forge), Some(url), installation, None, Lost::Reach, &bots);
        let waits = (forge == "gitlab").then_some(url);
        db::query!(
            "UPDATE projects SET forge = {forge}, repository_url = {url}, link_lost = {lost}, link_lost_reason = 'reach', \
               gitlab_pending_url = {waits} WHERE id = {project_id}"
        )
        .update()
        .await?;
    }
    Ok(())
}
