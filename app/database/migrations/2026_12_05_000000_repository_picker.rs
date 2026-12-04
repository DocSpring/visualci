//! The repository picker (sc-9027): setting the GitHub App up maps the installation and makes no projects; people pick
//! the repositories they want, and a queued job makes them into projects.
//!
//! `user_repositories` is every repository each person can reach through each installation, with their permission on
//! it, as of their last GitHub sign-in (which lists them anyway): the picker reads it with no GitHub call, so it pages
//! and searches hundreds of repositories at once.
//!
//! `repository_imports` is one choice of repositories to make into projects, and how far the job has got: the picker
//! shows its progress, and `/status` how long the oldest unfinished one has waited.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r#"
CREATE TABLE user_repositories (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    installation_id TEXT NOT NULL REFERENCES github_installations(installation_id) ON DELETE CASCADE,
    -- GitHub's ID for the repository, and its `owner/name`.
    repository_id TEXT NOT NULL,
    full_name TEXT NOT NULL,
    -- read, triage, write, maintain or admin.
    permission TEXT NOT NULL,
    private BOOLEAN NOT NULL DEFAULT false,
    archived BOOLEAN NOT NULL DEFAULT false,
    seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, installation_id, repository_id)
);
CREATE INDEX user_repositories_name ON user_repositories (user_id, lower(full_name));

CREATE TABLE repository_imports (
    id BIGSERIAL PRIMARY KEY,
    organization_id BIGINT NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    -- [{installation_id, repository_id, full_name}], in the order they're made.
    requested JSONB NOT NULL,
    -- [{project, repository}] made, and [{repository, reason}] not made, so far.
    linked JSONB NOT NULL DEFAULT '[]'::jsonb,
    skipped JSONB NOT NULL DEFAULT '[]'::jsonb,
    -- Set when the job has gone through every repository, or stopped on an error (`error`).
    finished_at TIMESTAMPTZ,
    error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX repository_imports_organization ON repository_imports (organization_id, created_at DESC);
CREATE INDEX repository_imports_unfinished ON repository_imports (created_at) WHERE finished_at IS NULL;
"#;
