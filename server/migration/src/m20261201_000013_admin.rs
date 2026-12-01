//! The admin MCP server (`/mcp/admin`): staff users, feedback marked handled, and an audit row for every admin call.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000013_admin"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE users ADD COLUMN staff BOOLEAN NOT NULL DEFAULT false; \
                 UPDATE users SET staff = true WHERE id IN (SELECT m.user_id FROM memberships m \
                   JOIN organizations o ON o.id = m.organization_id WHERE o.plan = 'staff'); \
                 ALTER TABLE feedback ADD COLUMN handled_at TIMESTAMPTZ, \
                   ADD COLUMN handled_by BIGINT REFERENCES users(id) ON DELETE SET NULL, \
                   ADD COLUMN handled_note TEXT; \
                 CREATE TABLE admin_audit ( \
                   id BIGSERIAL PRIMARY KEY, \
                   user_id BIGINT REFERENCES users(id) ON DELETE SET NULL, \
                   client TEXT, \
                   agent TEXT, \
                   tool TEXT NOT NULL, \
                   arguments JSONB NOT NULL DEFAULT '{}'::jsonb, \
                   reason TEXT, \
                   ok BOOLEAN NOT NULL, \
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now() \
                 ); \
                 CREATE INDEX admin_audit_created ON admin_audit (created_at DESC);",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP TABLE IF EXISTS admin_audit; \
                 ALTER TABLE feedback DROP COLUMN handled_at, DROP COLUMN handled_by, DROP COLUMN handled_note; \
                 ALTER TABLE users DROP COLUMN staff;",
            )
            .await?;
        Ok(())
    }
}
