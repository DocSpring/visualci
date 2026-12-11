//! The screenshots' organizations for each state of the two monthly quotas (domain::quotas): Hedy is the admin of all
//! of them, so Ada's organization lists, in most of the screenshots, stay as they are. Private only is Acme, and the
//! newcomer Katherine's.
//!
//! - **Parsekit:** only open source projects, using the pool (`app/quotas/open-source`).
//! - **Open Maps:** only open source, the pool used up, so its builds use the plan (`app/quotas/pool-full`).
//! - **Northwind:** a private project and an open source one (`app/quotas/both`).

use laravel::db;

use super::{seed_org, seed_project, seed_user};
use crate::models::{Organization, Project};

pub(super) async fn seed() -> laravel::Result<()> {
    let hedy = seed_user("Hedy Lamarr", "hedy@example.com", "hedy").await?.id;
    let parsekit = seed_org("parsekit", "Parsekit", hedy).await?;
    let parser = open_source(&parsekit, "parser", "Parser").await?;
    let grammar = open_source(&parsekit, "grammar", "Grammar").await?;
    spend(&parser, 142_250, 142_250).await?;
    spend(&grammar, 42_000, 42_000).await?;

    let maps = seed_org("openmaps", "Open Maps", hedy).await?;
    let tiles = open_source(&maps, "tiles", "Tiles").await?;
    spend(&tiles, 1_006_400, 1_000_000).await?;

    let northwind = seed_org("northwind", "Northwind", hedy).await?;
    let app = seed_project(&northwind, "app", "App").await?;
    let sdk = open_source(&northwind, "sdk", "SDK").await?;
    spend(&app, 8_200, 0).await?;
    spend(&sdk, 42_000, 42_000).await?;
    Ok(())
}

/// A project linked to a public GitHub repository under the MIT licence: open source, and public here.
async fn open_source(org: &Organization, slug: &str, name: &str) -> laravel::Result<Project> {
    let project = seed_project(org, slug, name).await?;
    let (id, url) = (project.id, format!("https://github.com/{}/{slug}", org.slug));
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = {url}, forge_installation = '1', \
           repository_public = true, open_source = true, open_source_note = 'Public, MIT.', public = true \
         WHERE id = {id}"
    )
    .update()
    .await?;
    Ok(project)
}

/// This month's builds for a project, in one transaction: `credits` in all, `pool` of them from the open source pool.
async fn spend(project: &Project, credits: i64, pool: i64) -> laravel::Result<()> {
    let (org_id, project_id, amount) = (project.organization_id, project.id, -credits);
    db::query!(
        "INSERT INTO credit_transactions (organization_id, amount, balance_after, kind, reference, project_id, \
           open_source_credits) \
         VALUES ({org_id}, {amount}, 0, 'build', 'Screenshots: the month so far', {project_id}, {pool})"
    )
    .insert()
    .await?;
    Ok(())
}
