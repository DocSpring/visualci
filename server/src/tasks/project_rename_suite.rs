//! `cargo loco task project:rename-suite project:<org>/<slug> from:<name> to:<name>`: move a project's builds from one
//! build name (suite) to another, with their baselines. For merging projects into one project per repository, where
//! each suite has its own build name: `docspring/docspring`'s PDF builds move from `default` to `pdf`, so CI runs
//! `visualci build create --name pdf` and keeps its baselines.

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

use crate::models::projects;

pub struct ProjectRenameSuite;

#[async_trait]
impl Task for ProjectRenameSuite {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "project:rename-suite".to_string(),
            detail: "Move a project's builds and baselines to another build name.\nUsage:\ncargo loco task \
                     project:rename-suite project:docspring/docspring from:default to:pdf"
                .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let reference = vars.cli_arg("project").map_err(|_| Error::string("project is required (org/slug)"))?;
        let from = vars.cli_arg("from").map_err(|_| Error::string("from is required"))?;
        let to = vars.cli_arg("to").map_err(|_| Error::string("to is required"))?;
        let (org, slug) = reference.split_once('/').ok_or_else(|| Error::string("project must be org/slug"))?;
        if to.is_empty() || to.len() > 100 {
            return Err(Error::string("to must be 1 to 100 characters"));
        }
        let project = projects::Model::find_by_slugs(&ctx.db, org, slug)
            .await
            .map_err(|_| Error::string(&format!("no project {reference}")))?;
        let txn = ctx.db.begin().await?;
        let existing = txn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT COUNT(*)::BIGINT AS n FROM builds WHERE project_id = $1 AND name = $2",
                [project.id.into(), to.into()],
            ))
            .await?
            .map_or(0, |r| r.try_get::<i64>("", "n").unwrap_or(0));
        if existing > 0 {
            return Err(Error::string(&format!("{reference} already has {existing} builds named {to}")));
        }
        let moved = txn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE builds SET name = $3 WHERE project_id = $1 AND name = $2",
                [project.id.into(), from.into(), to.into()],
            ))
            .await?
            .rows_affected();
        // Per-snapshot baselines, where that table exists.
        let has_baselines = txn
            .query_one_raw(Statement::from_string(
                DbBackend::Postgres,
                "SELECT to_regclass('baselines') IS NOT NULL AS present",
            ))
            .await?
            .is_some_and(|r| r.try_get::<bool>("", "present").unwrap_or(false));
        if has_baselines {
            txn.execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE baselines SET build_name = $3 WHERE project_id = $1 AND build_name = $2",
                [project.id.into(), from.into(), to.into()],
            ))
            .await?;
        }
        txn.commit().await?;
        println!("moved {moved} builds of {reference} from {from:?} to {to:?}");
        Ok(())
    }
}
