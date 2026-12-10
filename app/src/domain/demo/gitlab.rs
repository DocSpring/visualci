//! The screenshots' GitLab newcomer (sc-11968): Mary, signed in only with GitLab, admin of Orbit, an organization of
//! her own, so no other shot changes. Her Add repositories page is the GitLab one (`app/repositories/gitlab`). Orbit's
//! `rover` waits for VisualCI's bot to be invited (`app/project/gitlab-waiting`), and `lander` is linked through the bot,
//! its webhook's setup on its settings with a fixed secret (`app/project/settings/gitlab-webhook`).

use laravel::db;
use laravel::model::create;

use super::{seed_org, seed_project};
use crate::models::User;

/// Lander's webhook secret: fixed, so its settings shot doesn't change from one seed to the next.
const LANDER_SECRET: &str = "seeded0gitlab0webhook0secret00000000000";

pub(super) async fn seed() -> laravel::Result<()> {
    let mary =
        create!(User { pid: laravel::str::uuid7(), name: "Mary Jackson", email: "mary@example.com", staff: false })
            .await?;
    let id = mary.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'gitlab', '', '2001', 'mary', now(), now())"
    )
    .insert()
    .await?;
    db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {id}").update().await?;
    let orbit = seed_org("orbit", "Orbit", id).await?;
    let rover = seed_project(&orbit, "rover", "Rover").await?;
    let rover_id = rover.id;
    db::query!("UPDATE projects SET gitlab_pending_url = 'https://gitlab.com/orbit/rover' WHERE id = {rover_id}")
        .update()
        .await?;
    let lander = seed_project(&orbit, "lander", "Lander").await?;
    let (lander_id, sealed) =
        (lander.id, laravel::crypt::encrypt_string(LANDER_SECRET).map_err(|e| laravel::Error::msg(e.to_string()))?);
    db::query!(
        "UPDATE projects SET forge = 'gitlab', repository_url = 'https://gitlab.com/orbit/lander', repository_id = '4242', \
           forge_installation = 'bot', linked_by = {id}, gitlab_webhook_secret_enc = {sealed} WHERE id = {lander_id}"
    )
    .update()
    .await?;
    Ok(())
}
