//! Public galleries (sc-8533): a project's gallery can be turned off, and gallery images served from VisualCI's own
//! servers (Cloudflare's misses) cost a credit each.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000019_gallery"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE projects ADD COLUMN gallery_enabled BOOLEAN NOT NULL DEFAULT true;
                 ALTER TABLE credit_transactions DROP CONSTRAINT credit_transactions_kind_check,
                   ADD CONSTRAINT credit_transactions_kind_check CHECK (kind IN ('purchase', 'grant', 'build', \
                   'render', 'diff', 'summary', 'refund', 'adjustment', 'gallery'));",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DELETE FROM credit_transactions WHERE kind = 'gallery';
                 ALTER TABLE credit_transactions DROP CONSTRAINT credit_transactions_kind_check,
                   ADD CONSTRAINT credit_transactions_kind_check CHECK (kind IN ('purchase', 'grant', 'build', \
                   'render', 'diff', 'summary', 'refund', 'adjustment'));
                 ALTER TABLE projects DROP COLUMN gallery_enabled;",
            )
            .await?;
        Ok(())
    }
}
