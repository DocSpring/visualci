//! Merged pull requests: which branch merged into which, at which commit, from which head commit. A CI build at a merge
//! commit that carries snapshots forward (it ran none of the jobs whose inputs were unchanged since they last ran, on
//! the pull request's branch) takes the ones the pull request changed without a review from its builds up to that head
//! commit rather than the base branch's baseline, so they show on the base branch for one (`processing`).
//!
//! `build_groups.skipped` marks a group a subset build read from an earlier build because it ran none of the group's
//! jobs: it holds the baseline, not anything that build's run produced, so it says nothing of the branch's state then.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE merges (
    project_id bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    head_branch text NOT NULL,
    base_branch text NOT NULL,
    merge_commit text NOT NULL,
    -- The pull request's head commit when it merged; NULL when the forge didn't say.
    head_sha text,
    created_at timestamp with time zone NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, merge_commit, head_branch)
);
ALTER TABLE build_groups ADD COLUMN skipped boolean NOT NULL DEFAULT false;
";
