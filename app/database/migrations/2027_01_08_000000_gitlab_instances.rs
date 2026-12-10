//! Self-managed GitLab instances (sc-12318): an organization's admin registers its GitLab's base URL and an OAuth
//! application made there (its secret sealed with the app key), so people can sign in with their account on it.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE gitlab_instances (
  id bigserial PRIMARY KEY,
  pid uuid NOT NULL UNIQUE,
  organization_id bigint NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  base_url text NOT NULL,
  client_id text NOT NULL,
  client_secret_enc text NOT NULL,
  created_by bigint REFERENCES users(id) ON DELETE SET NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, base_url)
);
CREATE INDEX gitlab_instances_base_url ON gitlab_instances (base_url);
";
