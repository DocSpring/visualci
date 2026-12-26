//! Scheduled work pushes its result to a Gatus external endpoint when one is configured (each job's
//! `VISUALCI_<JOB>_HEARTBEAT_URL` and `_TOKEN`, [`crate::config::Heartbeats`]), so a run that failed, or no run at all,
//! alerts. Ported from today's server.

use laravel::http::client;

use envschema::Settings;

/// The jobs that push a heartbeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heartbeat {
    Emails,
    SignUps,
    Live,
    DevicePrune,
    ForgeSync,
    Retention,
    Demo,
    BuildsExpire,
    GroupsCheck,
    CreditOverrides,
    WebhookRedelivery,
    PlatformAddresses,
    Onboarding,
    BlobPreviews,
    ProjectWebhooks,
    GitlabSync,
    GitlabInstancesSync,
    ForgejoSync,
}

impl Heartbeats {
    /// A job's endpoint and token.
    #[must_use]
    pub fn of(&self, heartbeat: Heartbeat) -> (Option<&str>, Option<&str>) {
        let (url, token) = match heartbeat {
            Heartbeat::Emails => (&self.emails_url, &self.emails_token),
            Heartbeat::SignUps => (&self.signups_url, &self.signups_token),
            Heartbeat::Live => (&self.live_url, &self.live_token),
            Heartbeat::DevicePrune => (&self.device_prune_url, &self.device_prune_token),
            Heartbeat::ForgeSync => (&self.forge_sync_url, &self.forge_sync_token),
            Heartbeat::Retention => (&self.retention_url, &self.retention_token),
            Heartbeat::Demo => (&self.demo_url, &self.demo_token),
            Heartbeat::BuildsExpire => (&self.builds_expire_url, &self.builds_expire_token),
            Heartbeat::GroupsCheck => (&self.groups_check_url, &self.groups_check_token),
            Heartbeat::CreditOverrides => (&self.credit_overrides_url, &self.credit_overrides_token),
            Heartbeat::WebhookRedelivery => (&self.webhook_redelivery_url, &self.webhook_redelivery_token),
            Heartbeat::PlatformAddresses => (&self.platform_addresses_url, &self.platform_addresses_token),
            Heartbeat::Onboarding => (&self.onboarding_url, &self.onboarding_token),
            Heartbeat::BlobPreviews => (&self.blob_previews_url, &self.blob_previews_token),
            Heartbeat::ProjectWebhooks => (&self.project_webhooks_url, &self.project_webhooks_token),
            Heartbeat::GitlabSync => (&self.gitlab_sync_url, &self.gitlab_sync_token),
            Heartbeat::GitlabInstancesSync => (&self.gitlab_instances_sync_url, &self.gitlab_instances_sync_token),
            Heartbeat::ForgejoSync => (&self.forgejo_sync_url, &self.forgejo_sync_token),
        };
        (url.as_deref(), token.as_deref())
    }
}

/// Push a run's result. A failed push only logs: Gatus alerts on the missing heartbeat instead. Each push waits at most
/// 10 seconds, and one slower than a second says how long it took. On 7 Dec 2026 the builds sweep's logged work ended within
/// 0.2 s but the task took 5-10 s: its push waited on name lookups through a DNS server losing packets, holding the task and its
/// overlap lock (Sentry VISUALCI-PROD-SERVER-D).
pub async fn push(heartbeat: Heartbeat, result: Result<(), String>) {
    use laravel::time::ToSpan;
    let config = laravel::config();
    let (url, token) = config.section::<Heartbeats>().of(heartbeat);
    let Some(url) = url.map(str::to_string) else { return };
    let token = token.unwrap_or_default().to_string();
    let (success, error) = match result {
        Ok(()) => ("true", String::new()),
        Err(e) => ("false", e),
    };
    let started = std::time::Instant::now();
    let sent = client::post(url)
        .token(token)
        .timeout(10.seconds())
        .query([("success", success), ("error", error.as_str())])
        .await;
    let ms = started.elapsed().as_millis();
    match sent {
        Ok(response) if response.successful() => {
            if ms > 1000 {
                tracing::warn!(?heartbeat, ms, "heartbeat slow");
            }
        }
        Ok(response) => tracing::warn!(?heartbeat, status = %response.status(), ms, "heartbeat refused"),
        Err(e) => tracing::warn!(?heartbeat, error = %e, ms, "heartbeat failed"),
    }
}

/// Push a run's result, a failure only once `runs` runs in a row have failed: one passing failure (a timeout) doesn't
/// alert, and the next run that works clears the count. The runs in between push nothing, so the endpoint's heartbeat
/// interval has to cover them (`runs` x the schedule) for a run that never happens to still alert. When the count
/// can't be kept, the failure is pushed. `runs` 1 pushes every failure, as [`push`] does, and still counts it.
pub async fn push_after(heartbeat: Heartbeat, result: Result<(), String>, runs: i64) {
    use laravel::time::ToSpan;
    let key = format!("heartbeat:failed-runs:{heartbeat:?}");
    let error = match result {
        Ok(()) => {
            if let Err(e) = laravel::cache::forget(&key).await {
                tracing::warn!(?heartbeat, error = %e, "couldn't clear the heartbeat's failed runs");
            }
            return push(heartbeat, Ok(())).await;
        }
        Err(error) => error,
    };
    match laravel::cache::increment_or_add(&key, 1, 1.days()).await {
        Ok(failed) if failed < runs => {
            tracing::warn!(
                ?heartbeat,
                failed,
                runs,
                error,
                "a run failed; the heartbeat alerts once {runs} in a row do"
            );
        }
        Ok(1) => push(heartbeat, Err(error)).await,
        Ok(failed) => push(heartbeat, Err(format!("{error} ({failed} runs in a row failed)"))).await,
        Err(e) => {
            tracing::warn!(?heartbeat, error = %e, "couldn't count the heartbeat's failed runs");
            push(heartbeat, Err(error)).await;
        }
    }
}

/// Each scheduled job pushes its result to a [Gatus](https://gatus.io) external endpoint, so a run that failed, or no
/// run at all, alerts. Each pair is the endpoint's URL and its token; a job without a URL pushes nothing.
#[derive(Clone, Settings)]
#[settings(title = "Heartbeats")]
pub struct Heartbeats {
    /// Email delivery (the worker, every five minutes).
    #[env("VISUALCI_EMAILS_HEARTBEAT_URL")]
    pub emails_url: Option<String>,
    /// Email delivery's token.
    #[env("VISUALCI_EMAILS_HEARTBEAT_TOKEN", secret)]
    pub emails_token: Option<String>,
    /// Sign-up notices to the team.
    #[env("VISUALCI_SIGNUPS_HEARTBEAT_URL")]
    pub signups_url: Option<String>,
    /// Sign-up notices' token.
    #[env("VISUALCI_SIGNUPS_HEARTBEAT_TOKEN", secret)]
    pub signups_token: Option<String>,
    /// The live-update check (every minute): a notification reaches each process's listener.
    #[env("VISUALCI_LIVE_HEARTBEAT_URL")]
    pub live_url: Option<String>,
    /// The live-update check's token.
    #[env("VISUALCI_LIVE_HEARTBEAT_TOKEN", secret)]
    pub live_token: Option<String>,
    /// Pruning expired device sign-ins.
    #[env("VISUALCI_DEVICE_PRUNE_HEARTBEAT_URL")]
    pub device_prune_url: Option<String>,
    /// Device sign-in pruning's token.
    #[env("VISUALCI_DEVICE_PRUNE_HEARTBEAT_TOKEN", secret)]
    pub device_prune_token: Option<String>,
    /// Syncing access from GitHub (the hourly recheck).
    #[env("VISUALCI_FORGE_SYNC_HEARTBEAT_URL")]
    pub forge_sync_url: Option<String>,
    /// Forge access sync's token.
    #[env("VISUALCI_FORGE_SYNC_HEARTBEAT_TOKEN", secret)]
    pub forge_sync_token: Option<String>,
    /// Image retention (daily).
    #[env("VISUALCI_RETENTION_HEARTBEAT_URL")]
    pub retention_url: Option<String>,
    /// Image retention's token.
    #[env("VISUALCI_RETENTION_HEARTBEAT_TOKEN", secret)]
    pub retention_token: Option<String>,
    /// The demo organization's daily reset.
    #[env("VISUALCI_DEMO_HEARTBEAT_URL")]
    pub demo_url: Option<String>,
    /// The demo reset's token.
    #[env("VISUALCI_DEMO_HEARTBEAT_TOKEN", secret)]
    pub demo_token: Option<String>,
    /// The builds sweep (every minute).
    #[env("VISUALCI_BUILDS_EXPIRE_HEARTBEAT_URL")]
    pub builds_expire_url: Option<String>,
    /// The builds sweep's token.
    #[env("VISUALCI_BUILDS_EXPIRE_HEARTBEAT_TOKEN", secret)]
    pub builds_expire_token: Option<String>,
    /// The daily check of snapshot groups.
    #[env("VISUALCI_GROUPS_CHECK_HEARTBEAT_URL")]
    pub groups_check_url: Option<String>,
    /// The groups check's token.
    #[env("VISUALCI_GROUPS_CHECK_HEARTBEAT_TOKEN", secret)]
    pub groups_check_token: Option<String>,
    /// The daily reminder to organizations whose credit override ends within a week.
    #[env("VISUALCI_CREDIT_OVERRIDES_HEARTBEAT_URL")]
    pub credit_overrides_url: Option<String>,
    /// The credit override reminder's token.
    #[env("VISUALCI_CREDIT_OVERRIDES_HEARTBEAT_TOKEN", secret)]
    pub credit_overrides_token: Option<String>,
    /// The check for GitHub App deliveries that failed (every ten minutes), which asks GitHub to redeliver them.
    #[env("VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_URL")]
    pub webhook_redelivery_url: Option<String>,
    /// The redelivery check's token.
    #[env("VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_TOKEN", secret)]
    pub webhook_redelivery_token: Option<String>,
    /// Reading known platforms' published egress ranges (hourly; healthy while the copy kept is under two days old).
    #[env("VISUALCI_PLATFORM_ADDRESSES_HEARTBEAT_URL")]
    pub platform_addresses_url: Option<String>,
    /// The platform ranges check's token.
    #[env("VISUALCI_PLATFORM_ADDRESSES_HEARTBEAT_TOKEN", secret)]
    pub platform_addresses_token: Option<String>,
    /// Onboarding events to the team's webhook (every minute; fails when one waited over 10 minutes to be posted).
    #[env("VISUALCI_ONBOARDING_HEARTBEAT_URL")]
    pub onboarding_url: Option<String>,
    /// The onboarding events' token.
    #[env("VISUALCI_ONBOARDING_HEARTBEAT_TOKEN", secret)]
    pub onboarding_token: Option<String>,
    /// Image previews (every minute; fails after three failed runs, or over an hour behind the images stored).
    #[env("VISUALCI_BLOB_PREVIEWS_HEARTBEAT_URL")]
    pub blob_previews_url: Option<String>,
    /// The image previews' token.
    #[env("VISUALCI_BLOB_PREVIEWS_HEARTBEAT_TOKEN", secret)]
    pub blob_previews_token: Option<String>,
    /// Projects' webhook deliveries (every minute; fails when a delivery has been due for half an hour without an
    /// attempt, never because a team's endpoint is down).
    #[env("VISUALCI_PROJECT_WEBHOOKS_HEARTBEAT_URL")]
    pub project_webhooks_url: Option<String>,
    /// The webhook deliveries' token.
    #[env("VISUALCI_PROJECT_WEBHOOKS_HEARTBEAT_TOKEN", secret)]
    pub project_webhooks_token: Option<String>,
    /// The hourly GitLab sync (fails on a database error, a GitLab refusal, two GitLab failures in a row, or no bot).
    #[env("VISUALCI_GITLAB_SYNC_HEARTBEAT_URL")]
    pub gitlab_sync_url: Option<String>,
    /// The GitLab sync's token.
    #[env("VISUALCI_GITLAB_SYNC_HEARTBEAT_TOKEN", secret)]
    pub gitlab_sync_token: Option<String>,
    /// The hourly sync of organizations' own GitLabs, with the warnings before a project's token expires (fails on
    /// the database or the email queue, never because an organization's GitLab didn't answer).
    #[env("VISUALCI_GITLAB_INSTANCES_SYNC_HEARTBEAT_URL")]
    pub gitlab_instances_sync_url: Option<String>,
    /// Its token.
    #[env("VISUALCI_GITLAB_INSTANCES_SYNC_HEARTBEAT_TOKEN", secret)]
    pub gitlab_instances_sync_token: Option<String>,
    /// The hourly Forgejo sync (fails when Codeberg or the database can't answer, or the bot isn't configured).
    #[env("VISUALCI_FORGEJO_SYNC_HEARTBEAT_URL")]
    pub forgejo_sync_url: Option<String>,
    /// Its token.
    #[env("VISUALCI_FORGEJO_SYNC_HEARTBEAT_TOKEN", secret)]
    pub forgejo_sync_token: Option<String>,
}
