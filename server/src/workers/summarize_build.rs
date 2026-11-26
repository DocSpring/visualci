//! Writes AI summaries for a build with changes: one line per changed snapshot and one for the build.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    blobstore::BlobStore,
    models::{_entities::snapshot_pages, builds, organizations, projects, snapshots},
    settings::Settings,
    summaries::{self, ChangedPage},
    workers::github_check::{GithubCheckWorker, GithubCheckWorkerArgs},
};

pub struct SummarizeBuildWorker {
    pub ctx: AppContext,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct SummarizeBuildWorkerArgs {
    pub build_id: i64,
}

#[async_trait]
impl BackgroundWorker<SummarizeBuildWorkerArgs> for SummarizeBuildWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: SummarizeBuildWorkerArgs) -> Result<()> {
        let db = &self.ctx.db;
        let settings = Settings::from_context(&self.ctx)?;
        let Some(anthropic) = settings.anthropic.clone() else {
            return Ok(());
        };
        let store = BlobStore::from_context(&self.ctx)?;
        let build = builds::Model::find_by_id(db, args.build_id).await?;
        let project = projects::Model::find_by_id(db, build.project_id).await?;
        let changed: Vec<snapshots::Model> =
            snapshots::Model::for_build(db, build.id).await?.into_iter().filter(snapshots::Model::is_change).collect();
        if changed.is_empty() {
            return Ok(());
        }

        let mut pages = Vec::new();
        let mut images = 0;
        for snapshot in &changed {
            let rows = snapshot_pages::Entity::find()
                .filter(snapshot_pages::Column::SnapshotId.eq(snapshot.id))
                .filter(snapshot_pages::Column::State.eq("changed"))
                .order_by_asc(snapshot_pages::Column::Position)
                .all(db)
                .await?;
            if rows.is_empty() {
                pages.push(ChangedPage {
                    snapshot: snapshot.name.clone(),
                    page: None,
                    op: snapshot.state.clone(),
                    base_png: None,
                    head_png: None,
                    text_diff: String::new(),
                });
            }
            for row in rows {
                let mut fetch = async |sha: &Option<String>| -> Result<Option<Vec<u8>>> {
                    match sha {
                        Some(sha) if images < summaries::MAX_IMAGES => {
                            images += 1;
                            Ok(Some(store.get(sha).await?))
                        }
                        _ => Ok(None),
                    }
                };
                let base_png = fetch(&row.base_image).await?;
                let head_png = fetch(&row.head_image).await?;
                let diff = visualci_core::text::page_diff(
                    row.base_text.as_deref().unwrap_or(""),
                    row.head_text.as_deref().unwrap_or(""),
                    2,
                );
                let text_diff: String = diff.iter().map(|l| format!("{}{}\n", l.tag, l.text)).take(200).collect();
                pages.push(ChangedPage {
                    snapshot: snapshot.name.clone(),
                    page: row.head_index.or(row.base_index).map(|i| i as usize),
                    op: row.op.clone(),
                    base_png,
                    head_png,
                    text_diff,
                });
            }
        }

        let (per_snapshot, overall) = summaries::summarize(&anthropic, &pages).await?;
        for snapshot in changed {
            if let Some((_, text)) = per_snapshot.iter().find(|(name, _)| *name == snapshot.name) {
                let mut active = snapshot.into_active_model();
                active.summary = Set(Some(text.clone()));
                active.update(db).await?;
            }
        }
        if !overall.is_empty() {
            let mut active = build.clone().into_active_model();
            active.summary = Set(Some(overall));
            active.update(db).await?;
        }
        let reference = format!("summary for build {}/{}", project.slug, build.number);
        organizations::Model::add_credits(
            db,
            project.organization_id,
            -builds::CREDITS_PER_SUMMARY,
            "summary",
            Some(&reference),
        )
        .await?;
        GithubCheckWorker::perform_later(&self.ctx, GithubCheckWorkerArgs { build_id: build.id }).await?;
        Ok(())
    }
}
