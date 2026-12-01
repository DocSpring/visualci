//! Access follows the forge (sc-8507): forge identities instead of `users.github_*`, projects linked to a forge and a
//! repository URL instead of `github_repo`, membership roles admin, member and read with where each came from, and
//! invitations.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000017_forges"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "CREATE TABLE identities (
                   id BIGSERIAL PRIMARY KEY,
                   user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                   forge TEXT NOT NULL,
                   forge_user_id TEXT NOT NULL,
                   login TEXT NOT NULL,
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   UNIQUE (forge, forge_user_id)
                 );
                 CREATE INDEX identities_user_id ON identities (user_id);
                 CREATE INDEX identities_forge_login ON identities (forge, lower(login));
                 INSERT INTO identities (user_id, forge, forge_user_id, login)
                   SELECT id, 'github', github_id::TEXT, COALESCE(github_login, github_id::TEXT)
                   FROM users WHERE github_id IS NOT NULL;
                 ALTER TABLE users DROP COLUMN github_id, DROP COLUMN github_login;

                 ALTER TABLE projects ADD COLUMN forge TEXT, ADD COLUMN repository_url TEXT,
                   ADD COLUMN forge_installation TEXT;
                 UPDATE projects SET forge = 'github', repository_url = 'https://github.com/' || github_repo,
                   forge_installation = github_installation_id::TEXT
                   WHERE github_repo IS NOT NULL AND github_repo <> '';
                 ALTER TABLE projects DROP COLUMN github_repo, DROP COLUMN github_installation_id;
                 CREATE INDEX projects_repository ON projects (forge, lower(repository_url));
                 ALTER TABLE builds ADD COLUMN forge_check_id TEXT;
                 UPDATE builds SET forge_check_id = github_check_run_id::TEXT WHERE github_check_run_id IS NOT NULL;
                 ALTER TABLE builds DROP COLUMN github_check_run_id;

                 ALTER TABLE memberships DROP CONSTRAINT memberships_role_check,
                   ADD COLUMN source TEXT NOT NULL DEFAULT 'staff', ADD COLUMN synced_at TIMESTAMPTZ;
                 UPDATE memberships SET source = 'created', role = 'admin' WHERE role = 'owner';
                 ALTER TABLE memberships ALTER COLUMN source DROP DEFAULT,
                   ADD CONSTRAINT memberships_role_check CHECK (role IN ('admin', 'member', 'read')),
                   ADD CONSTRAINT memberships_source_check CHECK (source IN ('created', 'invite', 'staff', 'github'));

                 CREATE TABLE invitations (
                   id BIGSERIAL PRIMARY KEY,
                   pid UUID NOT NULL UNIQUE,
                   organization_id BIGINT NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
                   email TEXT,
                   forge TEXT,
                   login TEXT,
                   role TEXT NOT NULL CHECK (role IN ('admin', 'member', 'read')),
                   invited_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
                   accepted_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
                   accepted_at TIMESTAMPTZ,
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                   CHECK ((email IS NOT NULL) <> (login IS NOT NULL)),
                   CHECK ((login IS NULL) = (forge IS NULL))
                 );
                 CREATE UNIQUE INDEX invitations_pending_email ON invitations (organization_id, lower(email))
                   WHERE accepted_at IS NULL AND email IS NOT NULL;
                 CREATE UNIQUE INDEX invitations_pending_login ON invitations (organization_id, forge, lower(login))
                   WHERE accepted_at IS NULL AND login IS NOT NULL;",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP TABLE invitations;
                 ALTER TABLE memberships DROP CONSTRAINT memberships_role_check;
                 UPDATE memberships SET role = 'member' WHERE role = 'read';
                 UPDATE memberships SET role = 'owner' WHERE source = 'created';
                 ALTER TABLE memberships DROP COLUMN source, DROP COLUMN synced_at;
                 ALTER TABLE memberships ADD CONSTRAINT memberships_role_check
                   CHECK (role IN ('owner', 'admin', 'member'));
                 ALTER TABLE projects ADD COLUMN github_repo TEXT, ADD COLUMN github_installation_id BIGINT;
                 UPDATE projects SET github_repo = substr(repository_url, 20),
                   github_installation_id = forge_installation::BIGINT WHERE forge = 'github';
                 ALTER TABLE builds ADD COLUMN github_check_run_id BIGINT;
                 UPDATE builds SET github_check_run_id = forge_check_id::BIGINT WHERE forge_check_id IS NOT NULL;
                 ALTER TABLE builds DROP COLUMN forge_check_id;
                 DROP INDEX projects_repository;
                 ALTER TABLE projects DROP COLUMN forge, DROP COLUMN repository_url, DROP COLUMN forge_installation;
                 ALTER TABLE users ADD COLUMN github_id BIGINT UNIQUE, ADD COLUMN github_login TEXT;
                 UPDATE users u SET github_id = i.forge_user_id::BIGINT, github_login = i.login
                   FROM identities i WHERE i.user_id = u.id AND i.forge = 'github';
                 DROP TABLE identities;",
            )
            .await?;
        Ok(())
    }
}
