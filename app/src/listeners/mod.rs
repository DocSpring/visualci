//! Listeners for the domain's and the auth side's events (sc-8900).

use laravel::event::{Event, listener};

use crate::auth::sign_in::SignedUp;
use crate::models::{Organization, User};

/// A new account gets its own organization and project.
#[listener]
pub async fn give_new_users_an_organization(event: Event<SignedUp>) -> laravel::Result<()> {
    let user = User::find_or_fail(event.user_id).await?;
    Organization::create_personal(&user).await?;
    Ok(())
}

/// A default-branch CI build changed: Cloudflare's copies of the gallery URLs it touches are purged in the background,
/// when purges are configured.
#[listener]
pub async fn purge_the_gallery(event: Event<crate::events::BuildChanged>) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let Some(build) = crate::models::Build::find(event.build_id).await? else { return Ok(()) };
    if build.mode != "ci" {
        return Ok(());
    }
    crate::jobs::purge_gallery::PurgeGallery { build_id: Some(build.id), project_id: None, urls: vec![] }
        .dispatch()
        .await?;
    Ok(())
}
