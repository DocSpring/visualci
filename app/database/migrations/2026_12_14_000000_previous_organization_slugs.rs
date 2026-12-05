//! Organization slug renames: the slugs an organization had before, so its old addresses, project names
//! (`old/project`) and gallery URLs keep working: pages and galleries redirect to the new slug, and the API, MCP and
//! tokens accept the old one. No other organization can take a slug while it's here.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE previous_organization_slugs (
    slug text PRIMARY KEY,
    organization_id bigint NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    created_at timestamp with time zone NOT NULL DEFAULT now()
);
CREATE INDEX previous_organization_slugs_organization ON previous_organization_slugs (organization_id);
";
