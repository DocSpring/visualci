//! Manifest and group hashes for large suites (sc-8868). A build that sent group hashes records each group
//! (`build_groups`): its key, hash and size, and whether it matched its baseline, in which case processing carries its
//! snapshots forward from the baseline instead of the client sending them. `builds.group_depth` is how the build's
//! names were grouped (NULL: all but the last two segments), and `builds.manifest_same_as_build_id` the build a whole
//! manifest matched (then every snapshot is carried forward).
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261202_000042_build_groups"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE builds ADD COLUMN group_depth INTEGER, \
                   ADD COLUMN manifest_same_as_build_id BIGINT REFERENCES builds(id) ON DELETE SET NULL; \
                 CREATE TABLE build_groups ( \
                   build_id BIGINT NOT NULL REFERENCES builds(id) ON DELETE CASCADE, \
                   key TEXT NOT NULL, \
                   hash TEXT NOT NULL, \
                   snapshot_count INTEGER NOT NULL, \
                   unchanged BOOLEAN NOT NULL, \
                   shard INTEGER, \
                   created_at TIMESTAMPTZ NOT NULL DEFAULT now(), \
                   PRIMARY KEY (build_id, key));",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "DROP TABLE build_groups; \
                 ALTER TABLE builds DROP COLUMN group_depth, DROP COLUMN manifest_same_as_build_id;",
            )
            .await?;
        Ok(())
    }
}
