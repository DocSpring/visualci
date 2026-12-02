//! VisualCI's schema, in one migration (`schema.sql`). Storage was rebuilt from scratch on 3 Dec 2026 (sc-8868,
//! sc-8890): text and images by content, snapshot and page rows only where a build holds them, and groups read from
//! the build that holds them (`build_groups.source_build_id`, the `effective_snapshots` view). Nothing from before
//! was kept: production's database was reset and every project re-baselined.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261126_000001_schema"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared(include_str!("schema.sql")).await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP VIEW IF EXISTS effective_snapshots; \
                 DO $$ DECLARE t text; BEGIN \
                   FOR t IN SELECT tablename FROM pg_tables WHERE schemaname = 'public' AND tablename <> 'seaql_migrations' LOOP \
                     EXECUTE format('DROP TABLE IF EXISTS %I CASCADE', t); \
                   END LOOP; \
                 END $$;",
            )
            .await?;
        Ok(())
    }
}
