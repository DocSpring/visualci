//! Scheduled work pushes its result to a Gatus external endpoint when one is configured (each job's
//! `VISUALCI_<JOB>_HEARTBEAT_URL` and `_TOKEN`, [`crate::config::Heartbeats`]), so a run that failed, or no run at all,
//! alerts. Ported from today's server.

use laravel::http::client;

use crate::config::Heartbeats;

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
/// can't be kept, the failure is pushed.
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
        Ok(failed) => push(heartbeat, Err(format!("{error} ({failed} runs in a row failed)"))).await,
        Err(e) => {
            tracing::warn!(?heartbeat, error = %e, "couldn't count the heartbeat's failed runs");
            push(heartbeat, Err(error)).await;
        }
    }
}
