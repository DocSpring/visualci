//! `cargo loco task retention:prune [days:90] [dry_run:true]`: delete the images, PDFs and render rows nothing needs
//! any more (see `models::retention` for what's kept). Runs daily in production and pings its heartbeat when it
//! ends (`VISUALCI_RETENTION_HEARTBEAT_URL`, a Gatus external endpoint, with `VISUALCI_RETENTION_HEARTBEAT_TOKEN`):
//! Gatus alerts on a failed run and on a day with no run.

use loco_rs::prelude::*;

use crate::{
    blobstore::BlobStore,
    models::retention::{self, RETENTION_DAYS},
};

pub struct RetentionPrune;

#[async_trait]
impl Task for RetentionPrune {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "retention:prune".to_string(),
            detail: "Delete images nothing needs any more.\nUsage:\ncargo loco task retention:prune [days:90] \
                     [dry_run:true]"
                .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let days = match vars.cli_arg("days") {
            Ok(d) => d.parse().map_err(|_| Error::string("days must be a number"))?,
            Err(_) => RETENTION_DAYS,
        };
        if days < 30 {
            return Err(Error::string("days must be at least 30"));
        }
        let dry_run = vars.cli_arg("dry_run").is_ok_and(|v| v == "true");
        let store = BlobStore::from_context(ctx)?;
        let result = retention::prune(&ctx.db, Some(&store), days, dry_run).await;
        if dry_run {
            println!("retention (dry run, {days} days): would delete {}", result?);
            return Ok(());
        }
        let outcome = match &result {
            Ok(report) if report.store_errors > 0 => Err(format!("{} store deletes failed", report.store_errors)),
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        };
        heartbeat(outcome.clone()).await;
        println!("retention ({days} days): deleted {}", result?);
        outcome.map_err(|e| Error::string(&e))
    }
}

/// Push the run's result to the Gatus external endpoint, when one is configured. A failed push only logs: Gatus alerts
/// on the missing heartbeat instead.
async fn heartbeat(result: std::result::Result<(), String>) {
    let Ok(url) = std::env::var("VISUALCI_RETENTION_HEARTBEAT_URL") else { return };
    if url.is_empty() {
        return;
    }
    let token = std::env::var("VISUALCI_RETENTION_HEARTBEAT_TOKEN").unwrap_or_default();
    let (success, error) = match result {
        Ok(()) => ("true", String::new()),
        Err(e) => ("false", e),
    };
    let sent = reqwest::Client::new()
        .post(&url)
        .bearer_auth(token)
        .query(&[("success", success), ("error", error.as_str())])
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status);
    if let Err(e) = sent {
        tracing::warn!(error = %e, "retention heartbeat failed");
    }
}
