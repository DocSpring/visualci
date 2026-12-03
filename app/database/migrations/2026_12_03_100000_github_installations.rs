//! GitHub App installations (sc-9027, onboarding).
//!
//! `github_installations` is every installation of the VisualCI GitHub App VisualCI has heard of, from a person's
//! sign-in (GitHub lists the installations they can reach) or from the `installation` webhook, and the organization
//! it was set up for once someone has. `user_installations` is which installations each person can reach, as of their
//! last sign-in: the setup page and the checklist's "already installed on X" offers read it. `users.personal_organization_id`
//! is the organization signing up made.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r#"
CREATE TABLE github_installations (
    id BIGSERIAL PRIMARY KEY,
    -- GitHub's ID for the installation, as text like projects.forge_installation.
    installation_id TEXT NOT NULL UNIQUE,
    -- The account it's installed on: GitHub's ID, login and type ("User" or "Organization").
    account_id TEXT NOT NULL,
    account_login TEXT NOT NULL,
    account_type TEXT NOT NULL,
    -- The organization it was set up for: none until someone sets it up.
    organization_id BIGINT REFERENCES organizations(id) ON DELETE SET NULL,
    set_up_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    -- The GitHub user ID of whoever installed it (the `installation` webhook's sender): they may set it up for a
    -- GitHub organization without being one of its owners.
    installed_by TEXT,
    suspended_at TIMESTAMPTZ,
    -- Removed on GitHub. Kept so the account's organization is found again if the App is installed again.
    deleted_at TIMESTAMPTZ,
    -- What the last set-up did (projects made, repositories skipped and why), for the organization's page.
    setup_result JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX github_installations_organization ON github_installations (organization_id);
CREATE INDEX github_installations_account ON github_installations (account_id);

CREATE TABLE user_installations (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    installation_id TEXT NOT NULL REFERENCES github_installations(installation_id) ON DELETE CASCADE,
    seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, installation_id)
);
CREATE INDEX user_installations_installation ON user_installations (installation_id);

-- The organization signing up made: an installation on the person's own GitHub account is set up there.
ALTER TABLE users ADD COLUMN personal_organization_id BIGINT REFERENCES organizations(id) ON DELETE SET NULL;
"#;
