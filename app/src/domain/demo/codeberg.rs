//! The screenshots' Codeberg newcomer (sc-8518): Joan, signed in only with Codeberg, admin of Nebula, an organization
//! of her own, so no other shot changes. Her Add repositories page is the Codeberg one (`app/repositories/codeberg`).
//! Nebula's `comet` is linked through VisualCI's bot, with no build yet (its CI setup offers Woodpecker,
//! `app/project/codeberg-setup`), and its webhook waits for its admin, with a fixed secret
//! (`app/project/settings/codeberg-webhook`). Radia, also signed in only with Codeberg, has her own organization and no
//! project yet (`app/org/codeberg-newcomer`).

use laravel::db;
use laravel::model::create;

use super::{seed_org, seed_project};
use crate::models::User;

/// Comet's webhook secret: fixed, so its settings shot doesn't change from one seed to the next.
const COMET_SECRET: &str = "seeded0codeberg0webhook0secret000000000";

pub(super) async fn seed() -> laravel::Result<()> {
    let joan =
        create!(User { pid: laravel::str::uuid7(), name: "Joan Clarke", email: "joan@example.com", staff: false })
            .await?;
    let id = joan.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'forgejo', '', '3001', 'joan', now(), now())"
    )
    .insert()
    .await?;
    db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {id}").update().await?;
    let nebula = seed_org("nebula", "Nebula", id).await?;
    let comet = seed_project(&nebula, "comet", "Comet").await?;
    let (comet_id, sealed) =
        (comet.id, laravel::crypt::encrypt_string(COMET_SECRET).map_err(|e| laravel::Error::msg(e.to_string()))?);
    db::query!(
        "UPDATE projects SET forge = 'forgejo', repository_url = 'https://codeberg.org/nebula/comet', \
           repository_id = '5150', forge_installation = 'bot', linked_by = {id}, gitlab_webhook_secret_enc = {sealed} \
         WHERE id = {comet_id}"
    )
    .update()
    .await?;
    radia().await
}

/// Radia, new and signed in only with Codeberg: her own organization and no project, so its first screen offers a
/// Codeberg repository first.
async fn radia() -> laravel::Result<()> {
    let radia =
        create!(User { pid: laravel::str::uuid7(), name: "Radia Perlman", email: "radia@example.com", staff: false })
            .await?;
    let id = radia.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'forgejo', '', '3002', 'radia', now(), now())"
    )
    .insert()
    .await?;
    db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {id}").update().await?;
    seed_org("radia", "Radia Perlman", id).await?;
    Ok(())
}
