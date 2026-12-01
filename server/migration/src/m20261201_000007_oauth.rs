use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// OAuth for the MCP server: oauth-provider's tables (clients, codes, token families and tokens), as its PostgreSQL
/// storage defines them.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared(oauth_provider_postgres::SCHEMA).await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared("DROP TABLE oauth_tokens, oauth_families, oauth_codes, oauth_clients;")
            .await?;
        Ok(())
    }
}
