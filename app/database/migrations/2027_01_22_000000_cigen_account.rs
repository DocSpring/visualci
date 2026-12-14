//! cigen's pass store on the account page (sc-9205, `domain::cigen_account`).
//!
//! - `cigen_passes.repository`: the repository's `owner/name` from the token of the run that recorded the pass, so the
//!   page can name it. Passes match by `repository_id` alone; the name is only shown. Older passes have none.
//! - `cigen_trusted_refs`: branches, for one repository, whose pushes record trusted passes as the default branch's do
//!   (release branches). They belong to the owner that listed them: a repository moved to another owner leaves them
//!   behind. `pattern` is a branch name, or one ending in `*` for every branch that starts with the rest.
//! - `cigen_pass_events`: what happened to passes (recorded, expired, purged, and who purged them), apart from the
//!   passes themselves, so "why did this run?" can answer after a pass has gone. Events are deleted after 30 days.
use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE cigen_passes ADD COLUMN repository text;

CREATE TABLE cigen_trusted_refs (
    id bigserial PRIMARY KEY,
    owner_id bigint NOT NULL,
    repository_id bigint NOT NULL,
    pattern text NOT NULL,
    added_by bigint REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT cigen_trusted_refs_one UNIQUE (owner_id, repository_id, pattern)
);
CREATE INDEX cigen_trusted_refs_repository ON cigen_trusted_refs (repository_id);

CREATE TABLE cigen_pass_events (
    id bigserial PRIMARY KEY,
    owner_id bigint NOT NULL,
    repository_id bigint NOT NULL,
    -- recorded, expired or purged
    kind text NOT NULL CHECK (kind IN ('recorded', 'expired', 'purged')),
    scope text NOT NULL,
    key text NOT NULL,
    job text NOT NULL,
    sha text NOT NULL,
    ref text NOT NULL,
    by_user bigint REFERENCES users(id) ON DELETE SET NULL,
    at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX cigen_pass_events_key ON cigen_pass_events (repository_id, key);
CREATE INDEX cigen_pass_events_job ON cigen_pass_events (repository_id, job, at);
CREATE INDEX cigen_pass_events_owner_at ON cigen_pass_events (owner_id, at);
CREATE INDEX cigen_pass_events_at ON cigen_pass_events (at);
";
