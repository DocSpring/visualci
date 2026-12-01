//! Self-managed GitLab instances. An organization registers its instance (base URL and the OAuth application its admin
//! made there, the secret encrypted with `secrets::encrypt`). People sign in there, so an identity names its site: ''
//! for github.com and gitlab.com, the instance's base URL otherwise (GitLab user IDs repeat across instances). A project
//! on an instance reaches it with an access token its admin pasted (a project or group access token), encrypted.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000024_gitlab_instances"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE gitlab_instances (
                   id BIGSERIAL PRIMARY KEY,
                   pid UUID NOT NULL UNIQUE,
                   organization_id BIGINT NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
                   base_url TEXT NOT NULL,
                   client_id TEXT NOT NULL,
                   client_secret_enc TEXT NOT NULL,
                   created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   UNIQUE (organization_id, base_url)
                 );
                 CREATE INDEX gitlab_instances_base_url ON gitlab_instances (base_url);
                 ALTER TABLE identities ADD COLUMN site TEXT NOT NULL DEFAULT '',
                   DROP CONSTRAINT identities_forge_forge_user_id_key,
                   ADD CONSTRAINT identities_forge_site_user UNIQUE (forge, site, forge_user_id);
                 ALTER TABLE projects ADD COLUMN forge_token_enc TEXT;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE projects DROP COLUMN forge_token_enc;
                 DELETE FROM identities WHERE site <> '';
                 ALTER TABLE identities DROP CONSTRAINT identities_forge_site_user, DROP COLUMN site,
                   ADD CONSTRAINT identities_forge_forge_user_id_key UNIQUE (forge, forge_user_id);
                 DROP TABLE gitlab_instances;",
            )
            .await?;
        Ok(())
    }
}
