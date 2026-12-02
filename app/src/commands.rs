//! Console commands the scheduler runs (`configure`'s schedule), each pushing its result to its heartbeat. The builds
//! sweep (expiry) is the processing side's.

use laravel::console::{Console, clap, command};

use crate::domain::{downloads, retention};
use crate::heartbeat;
use crate::storage::BlobStore;

/// `retention:prune`, daily: delete the images, PDFs, render rows and page texts nothing needs any more (see
/// `domain::retention` for what's kept), and bulk downloads older than a day (`domain::downloads`). Pushes its result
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
        let outcome = match (&result, &pruned) {
            (Ok(report), _) if report.store_errors > 0 => Err(format!("{} store deletes failed", report.store_errors)),
            (Err(e), _) => Err(e.to_string()),
            (_, Err(e)) => Err(format!("pruning downloads: {e}")),
            _ => Ok(()),
        };
        if let Ok(n) = &pruned {
            console.line(format!("downloads: deleted {n}"));
        }
        heartbeat::push("VISUALCI_RETENTION_HEARTBEAT", outcome.clone()).await;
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
        heartbeat::push("VISUALCI_GROUPS_CHECK_HEARTBEAT", outcome.clone()).await;
        outcome.map_err(laravel::Error::msg)?;
        console.line("groups:check: every sourced group has its rows");
        Ok(())
    }
}
