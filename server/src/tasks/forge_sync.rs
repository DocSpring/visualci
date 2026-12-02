//! `cargo loco task forge:sync`: recheck every forge-derived membership through the forge app's installations, so
//! access lost without a webhook goes within the hour (an hourly CronJob). People the forge can't answer for are left
//! as they were: their `synced_at` ages, which `/status` reports as `oldest_forge_sync_seconds`, and the run's
//! heartbeat (`VISUALCI_FORGE_SYNC_HEARTBEAT_URL` and `_TOKEN`, a Gatus external endpoint) reports a failure. The task
//! itself fails only when the sync can't run at all (the database), since a failed CronJob holds up deploys. It also
//! adds GitLab projects' webhooks where VisualCI's bot has become a Maintainer since they were linked, and fails its
//! heartbeat when the GitLab bot's token expires within 30 days.

use loco_rs::prelude::*;

use crate::{access, forge::Forge, settings::Settings};

pub struct ForgeSync;

/// How many days before the GitLab bot's token expires the sync's heartbeat starts failing.
pub const BOT_TOKEN_WARN_DAYS: i64 = 30;

#[async_trait]
impl Task for ForgeSync {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "forge:sync".to_string(),
            detail: "Recheck everyone's forge-derived access.\nUsage:\ncargo loco task forge:sync".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let settings = Settings::from_context(ctx)?;
        let mut failed_total = 0;
        // Each configured forge, then each organization's self-managed GitLab instance (its people sign in there).
        let mut forges = Forge::all(&settings);
        for instance in crate::models::gitlab_instances::all(&ctx.db).await? {
            match crate::models::gitlab_instances::forge(&settings, &instance) {
                Some(forge) => forges.push(forge),
                None => println!("gitlab {}: can't read its secrets", instance.base_url),
            }
        }
        for forge in forges {
            let (people, changed, failed) = match access::sync_all(&ctx.db, &settings, &forge).await {
                Ok(r) => r,
                Err(e) => {
                    crate::heartbeat::push("VISUALCI_FORGE_SYNC_HEARTBEAT", Err(e.to_string())).await;
                    return Err(e);
                }
            };
            let site = if forge.site().is_empty() { String::new() } else { format!(" {}", forge.site()) };
            println!(
                "{}{site}: {people} people checked, {changed} memberships changed, {failed} failed",
                forge.kind().as_str()
            );
            match access::recheck_links(&ctx.db, &settings, &forge).await {
                Ok(0) => {}
                Ok(n) => println!("{}{site}: {n} projects unlinked (their linker lost access)", forge.kind().as_str()),
                Err(e) => tracing::warn!(error = %e, "rechecking repository links"),
            }
            failed_total += failed;
        }
        // Each linked project's repository is checked once a day, in an hour of its own: one gone private makes the
        // project private, one no longer open source stops drawing from the pool. The webhook catches most changes
        // first.
        match crate::open_source::recheck_due(ctx).await {
            Ok(changed) => println!("repositories: {changed} projects made private or no longer open source"),
            Err(e) => {
                crate::heartbeat::push("VISUALCI_FORGE_SYNC_HEARTBEAT", Err(e.to_string())).await;
                return Err(e);
            }
        }
        // Builds waiting on branches deleted without a pull request: the forge doesn't send that event to VisualCI (the
        // app has no Contents permission), so each such branch is asked about once a day.
        match crate::workers::close_deleted_branches(ctx, 500).await {
            Ok(0) => {}
            Ok(n) => println!("branches: {n} builds of deleted branches closed"),
            Err(e) => tracing::warn!(error = %e, "closing builds of deleted branches"),
        }
        // GitLab projects whose webhook isn't working yet: their bot may have become a Maintainer since they were
        // linked, so VisualCI can add it now.
        let waiting = crate::models::_entities::projects::Entity::find()
            .filter(crate::models::_entities::projects::Column::Forge.eq("gitlab"))
            .filter(crate::models::_entities::projects::Column::ForgeWebhookAt.is_null())
            .all(&ctx.db)
            .await?;
        for project in waiting {
            match access::add_gitlab_webhook(&ctx.db, &settings, project).await {
                Ok((p, true)) => println!("gitlab: added the webhook to {}", p.repository_url.unwrap_or_default()),
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "adding a GitLab webhook"),
            }
        }
        // The GitLab bot's token: an expired one stops every status, note and access check, so warn a month ahead.
        let mut problems = Vec::new();
        if failed_total > 0 {
            problems.push(format!("{failed_total} people couldn't be checked; see the task's log"));
        }
        if let Some(gitlab) = settings.gitlab.as_ref().filter(|g| g.bot_token.is_some()) {
            match crate::forge::gitlab::bot_token_days_left(gitlab).await {
                Ok(Some(days)) if days < BOT_TOKEN_WARN_DAYS => problems.push(format!(
                    "the GitLab bot's token expires in {days} days: make a new one (1Password visualci-gitlab-bot-token)"
                )),
                Ok(Some(days)) => println!("gitlab: the bot's token expires in {days} days"),
                Ok(None) => println!("gitlab: the bot's token doesn't expire"),
                Err(e) => problems.push(e.to_string()),
            }
        }
        let outcome = if problems.is_empty() { Ok(()) } else { Err(problems.join("; ")) };
        crate::heartbeat::push("VISUALCI_FORGE_SYNC_HEARTBEAT", outcome).await;
        Ok(())
    }
}
