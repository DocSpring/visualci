//! Deleting a project: `deleted_at` hides it at once (lists, URLs, tokens, uploads, webhooks), and the purge
//! (`domain::project_deletion`) removes its rows and blob objects 7 days later. Until then staff can restore it.
//!
//! The slug is unique only among live projects (a partial index), so a new project, or a repository picked again,
//! can take a deleted project's slug at once. Restoring refuses while a live project has it.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
ALTER TABLE projects ADD COLUMN deleted_at TIMESTAMPTZ;
ALTER TABLE projects ADD COLUMN deleted_by BIGINT REFERENCES users(id) ON DELETE SET NULL;
ALTER TABLE projects DROP CONSTRAINT projects_organization_id_slug_key;
CREATE UNIQUE INDEX projects_organization_slug_live ON projects (organization_id, slug) WHERE deleted_at IS NULL;
CREATE INDEX projects_deleted ON projects (deleted_at) WHERE deleted_at IS NOT NULL;
CREATE INDEX projects_deleted_by ON projects (deleted_by) WHERE deleted_by IS NOT NULL;
";
