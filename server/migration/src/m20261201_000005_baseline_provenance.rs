//! Where each baseline came from, so local approvals apply only to their own branch and show on its next CI build,
//! and what a build has been charged for already (`/compare` charges as it goes; finalizing charges the rest).
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000005_baseline_provenance"
    }
}

const UP: &str = r"
-- ci or local: the mode of the build whose approval made the row. Local rows apply only on their own branch.
ALTER TABLE baselines ADD COLUMN IF NOT EXISTS mode TEXT NOT NULL DEFAULT 'ci';
UPDATE baselines bl SET mode = b.mode FROM builds b WHERE b.id = bl.build_id;
DELETE FROM baselines bl USING snapshots s WHERE s.id = bl.snapshot_id AND s.platform = 'visualci';
-- The baseline row a snapshot was compared with (NULL when it came from the anchor build's own snapshots).
ALTER TABLE snapshots ADD COLUMN IF NOT EXISTS baseline_id BIGINT REFERENCES baselines(id) ON DELETE SET NULL;
-- What the build has been charged for so far: {snapshot_checks, text_diffs, image_diffs, rendered_pages}.
ALTER TABLE builds ADD COLUMN IF NOT EXISTS charged JSONB NOT NULL DEFAULT '{}';
";

const DOWN: &str = r"
ALTER TABLE builds DROP COLUMN IF EXISTS charged;
ALTER TABLE snapshots DROP COLUMN IF EXISTS baseline_id;
ALTER TABLE baselines DROP COLUMN IF EXISTS mode;
";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(UP).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(DOWN).await?;
        Ok(())
    }
}
