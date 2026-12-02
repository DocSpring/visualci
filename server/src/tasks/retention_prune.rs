//! `cargo loco task retention:prune [days:90] [dry_run:true]`: delete the images, PDFs and render rows nothing needs
//! any more (see `models::retention` for what's kept), and bulk downloads older than a day (`models::downloads`).
//! Runs daily in production and pings its heartbeat when it ends (`VISUALCI_RETENTION_HEARTBEAT_URL`, a Gatus
//! external endpoint, with `VISUALCI_RETENTION_HEARTBEAT_TOKEN`): Gatus alerts on a failed run and on a day with no
//! run.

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
        // Bulk downloads older than a day, and their archives
        let downloads = crate::models::downloads::Model::prune(&ctx.db, Some(&store)).await;
        let outcome = match (&result, &downloads) {
            (Ok(report), _) if report.store_errors > 0 => Err(format!("{} store deletes failed", report.store_errors)),
            (Err(e), _) => Err(e.to_string()),
            (_, Err(e)) => Err(format!("pruning downloads: {e}")),
            _ => Ok(()),
        };
        if let Ok(n) = &downloads {
            println!("downloads: deleted {n}");
        }
        crate::heartbeat::push("VISUALCI_RETENTION_HEARTBEAT", outcome.clone()).await;
        println!("retention ({days} days): deleted {}", result?);
        outcome.map_err(|e| Error::string(&e))
    }
}
