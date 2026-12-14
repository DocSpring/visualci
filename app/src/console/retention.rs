//! Retention's commands, run daily by the schedule (`console`), each pushing its result to its heartbeat.

use laravel::console::{Console, clap, command};

use super::heartbeat;
use crate::domain::{cigen_store, downloads, retention};
use crate::storage::BlobStore;

/// `retention:prune`, daily: delete the images, PDFs, render rows and page texts nothing needs any more (see
/// `domain::retention` for what's kept), bulk downloads older than a day (`domain::downloads`), and cigen's passes
/// not recorded or found for 30 days (`domain::cigen_store`). Pushes its result
/// to `VISUALCI_RETENTION_HEARTBEAT_URL` (and `_TOKEN`): Gatus alerts on a failed run and on a day with no run.
#[derive(clap::Parser)]
#[command(name = "retention:prune")]
pub struct RetentionPrune {
    /// Keep every build from this many days (at least 30).
    #[arg(long, default_value_t = retention::RETENTION_DAYS)]
    days: i32,
    /// Only count what would go.
    #[arg(long)]
    dry_run: bool,
}

#[command]
impl RetentionPrune {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        if self.days < 30 {
            return Err(laravel::Error::msg("days must be at least 30"));
        }
        let store = BlobStore::current().await?;
        let result = retention::prune(Some(&store), self.days, self.dry_run).await;
        if self.dry_run {
            console.line(format!("retention (dry run, {} days): would delete {}", self.days, result?));
            return Ok(());
        }
        // Bulk downloads older than a day, and their archives.
        let pruned = downloads::prune(Some(&store)).await;
        // cigen's passes not recorded or found for 30 days
        let expired = cigen_store::expire().await;
        let outcome = match (&result, &pruned, &expired) {
            (Ok(report), _, _) if report.store_errors > 0 => {
                Err(format!("{} store deletes failed", report.store_errors))
            }
            (Err(e), _, _) => Err(e.to_string()),
            (_, Err(e), _) => Err(format!("pruning downloads: {e}")),
            (_, _, Err(e)) => Err(format!("expiring cigen passes: {e}")),
            _ => Ok(()),
        };
        if let Ok(n) = &pruned {
            console.line(format!("downloads: deleted {n}"));
        }
        if let Ok(n) = &expired {
            console.line(format!("cigen passes: expired {n}"));
        }
        heartbeat::push(heartbeat::Heartbeat::Retention, outcome.clone()).await;
        console.line(format!("retention ({} days): deleted {}", self.days, result?));
        outcome.map_err(laravel::Error::msg)
    }
}

/// `groups:check`, nightly: every group a build reads from another build still has rows there
/// ([`retention::empty_groups`], docs/design-storage.md). A group that resolves to no rows shows its build with
/// snapshots missing, so any fails the run and its heartbeat (`VISUALCI_GROUPS_CHECK_HEARTBEAT_URL` and `_TOKEN`).
#[derive(clap::Parser)]
#[command(name = "groups:check")]
pub struct GroupsCheck;

#[command]
impl GroupsCheck {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let outcome = match retention::empty_groups().await {
            Ok(empty) if empty.is_empty() => Ok(()),
            Ok(empty) => {
                let shown: Vec<String> =
                    empty.iter().take(20).map(|(build, key)| format!("build {build} group {key:?}")).collect();
                Err(format!("{} groups resolve to no rows: {}", empty.len(), shown.join(", ")))
            }
            Err(e) => Err(e.to_string()),
        };
        heartbeat::push(heartbeat::Heartbeat::GroupsCheck, outcome.clone()).await;
        outcome.map_err(laravel::Error::msg)?;
        console.line("groups:check: every sourced group has its rows");
        Ok(())
    }
}

/// `blobs:check`, on demand: every blob a snapshot needs (its source file, its pages' images and diff overlays) is in
/// the store ([`retention::missing_blobs`]). Read-only: one request to the store per distinct blob. Fails, listing the
/// first 20, when any is missing.
#[derive(clap::Parser)]
#[command(name = "blobs:check")]
pub struct BlobsCheck;

#[command]
impl BlobsCheck {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let store = BlobStore::current().await?;
        let missing = retention::missing_blobs(&store).await?;
        if !missing.is_empty() {
            let shown: Vec<&str> = missing.iter().take(20).map(String::as_str).collect();
            return Err(laravel::Error::msg(format!(
                "{} blobs snapshots need aren't in the store: {}",
                missing.len(),
                shown.join(", ")
            )));
        }
        console.line("blobs:check: every blob a snapshot needs is in the store");
        Ok(())
    }
}
