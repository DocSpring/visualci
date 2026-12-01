//! Per-snapshot baselines and environments.
//!
//! A build used to be a baseline only once every change in it was approved. Now each approved snapshot is a baseline
//! row of its own, found by the nearest ancestor commit, then the branch's latest, then the default branch's.
//! Client-made images (screenshots) keep a set per environment (`ci`, `local-mac`, `local-linux`); documents and text
//! keep one shared set (environment `''`).
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000004_baselines"
    }
}

const UP: &str = r"
ALTER TABLE builds ADD COLUMN environment TEXT NOT NULL DEFAULT 'ci';
-- Where it ran: {provider, job_url} in CI; {user, machine, dirty} on a laptop.
ALTER TABLE builds ADD COLUMN environment_info JSONB NOT NULL DEFAULT '{}';
UPDATE builds SET environment = 'local' WHERE mode = 'local';

-- The build's environment for images; '' (the shared set) for documents and text.
ALTER TABLE snapshots ADD COLUMN environment TEXT NOT NULL DEFAULT '';
-- Set when the snapshot passed by exactly matching another environment's approved image.
ALTER TABLE snapshots ADD COLUMN matched_environment TEXT;
UPDATE snapshots s SET environment = b.environment FROM builds b WHERE b.id = s.build_id AND s.kind = 'image';

CREATE TABLE baselines (
  id BIGSERIAL PRIMARY KEY,
  project_id BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  build_name TEXT NOT NULL,
  name TEXT NOT NULL,
  platform TEXT NOT NULL DEFAULT '',
  environment TEXT NOT NULL DEFAULT '',
  branch TEXT NOT NULL,
  commit_sha TEXT NOT NULL,
  build_id BIGINT NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
  -- NULL: the snapshot's removal was approved.
  snapshot_id BIGINT REFERENCES snapshots(id) ON DELETE CASCADE,
  approved_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
  -- auto (a build with nothing to review, or the project's first) or review (someone approved it)
  approval TEXT NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX baselines_by_commit ON baselines (project_id, build_name, commit_sha);
CREATE INDEX baselines_by_branch ON baselines (project_id, build_name, branch, name, platform, environment, id DESC);

-- Every approved change in completed CI builds so far, oldest first.
INSERT INTO baselines (project_id, build_name, name, platform, environment, branch, commit_sha, build_id, snapshot_id,
                       approval, created_at)
SELECT b.project_id, b.name, s.name, s.platform, s.environment, b.branch, b.commit_sha, b.id,
       CASE WHEN s.state = 'removed' THEN NULL ELSE s.id END,
       CASE WHEN b.review_state = 'auto_approved' THEN 'auto' ELSE 'review' END,
       COALESCE(b.completed_at, b.created_at)
FROM builds b JOIN snapshots s ON s.build_id = b.id
WHERE b.mode = 'ci' AND b.state = 'completed' AND s.state IN ('added', 'changed', 'removed') AND s.platform <> 'visualci'
  AND (b.review_state IN ('approved', 'auto_approved') OR s.review = 'approved')
ORDER BY b.id, s.id;
";

const DOWN: &str = r"
DROP TABLE baselines;
ALTER TABLE snapshots DROP COLUMN matched_environment;
ALTER TABLE snapshots DROP COLUMN environment;
ALTER TABLE builds DROP COLUMN environment_info;
ALTER TABLE builds DROP COLUMN environment;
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
