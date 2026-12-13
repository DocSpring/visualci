//! cigen's pass-record store (sc-9205, `domain::cigen_store`): a job cigen skipped because the same inputs passed
//! before is a row here.
//!
//! `cigen_passes` holds one pass for each repository, scope and key. A pass holds what the protocol names and nothing
//! from the job itself: the key, the job's name, the commit and ref its token was for, a link to its run, the run
//! attempt and cigen's version. `scope` is `trusted` or the ref that wrote it (`refs/pull/7/merge`). A pass expires 30
//! days after `last_hit_at`, when it was recorded or last found.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE cigen_passes (
    id bigserial PRIMARY KEY,
    repository_id bigint NOT NULL,
    owner_id bigint NOT NULL,
    scope text NOT NULL,
    key text NOT NULL,
    job text NOT NULL,
    sha text NOT NULL,
    ref text NOT NULL,
    run_url text,
    run_attempt integer,
    cigen_version text,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    last_hit_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT cigen_passes_one UNIQUE (repository_id, scope, key)
);
CREATE INDEX cigen_passes_owner ON cigen_passes (owner_id);
CREATE INDEX cigen_passes_last_hit ON cigen_passes (last_hit_at);
";
