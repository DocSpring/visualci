//! `cargo loco task project:prune-suite project:<org>/<slug> suite:<name> before:<build number>`: start a suite over
//! from a build. Deletes the suite's builds numbered below it (their snapshots, pages and baselines go with them), and
//! the snapshots later builds only carried forward from those builds, whose names no remaining build produced itself.
//! For a suite whose first builds came from an import with other names (docspring/docspring's pdf suite), so nothing
//! from them rides along. Pre-launch only: deleted builds can't be brought back.

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

use crate::models::projects;

pub struct ProjectPruneSuite;

#[async_trait]
impl Task for ProjectPruneSuite {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "project:prune-suite".to_string(),
            detail:
                "Delete a suite's builds before one build, and snapshots carried forward from them.\nUsage:\ncargo \
                     loco task project:prune-suite project:docspring/docspring suite:pdf before:6"
                    .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let reference = vars.cli_arg("project").map_err(|_| Error::string("project is required (org/slug)"))?;
        let suite = vars.cli_arg("suite").map_err(|_| Error::string("suite is required"))?;
        let before: i32 = vars
            .cli_arg("before")
            .map_err(|_| Error::string("before is required (a build number)"))?
            .parse()
            .map_err(|_| Error::string("before must be a build number"))?;
        let (org, slug) = reference.split_once('/').ok_or_else(|| Error::string("project must be org/slug"))?;
        let project = projects::Model::find_by_slugs(&ctx.db, org, slug)
            .await
            .map_err(|_| Error::string(&format!("no project {reference}")))?;
        let txn = ctx.db.begin().await?;
        let deleted = txn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "DELETE FROM builds WHERE project_id = $1 AND name = $2 AND number < $3",
                [project.id.into(), suite.into(), before.into()],
            ))
            .await?
            .rows_affected();
        // Carried-forward snapshots whose names no remaining build of the suite sent itself.
        let carried = txn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "DELETE FROM snapshots s USING builds b WHERE s.build_id = b.id AND b.project_id = $1 AND b.name = $2 \
                   AND s.carried_forward AND NOT EXISTS ( \
                     SELECT 1 FROM snapshots o JOIN builds ob ON ob.id = o.build_id \
                     WHERE ob.project_id = $1 AND ob.name = $2 AND NOT o.carried_forward \
                       AND o.name = s.name AND o.platform = s.platform)",
                [project.id.into(), suite.into()],
            ))
            .await?
            .rows_affected();
        txn.commit().await?;
        println!(
            "{reference} suite {suite:?}: deleted {deleted} builds before #{before} and {carried} snapshots carried forward from them"
        );
        Ok(())
    }
}
