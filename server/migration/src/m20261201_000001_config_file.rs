//! `visualci.yml`: the config each build was sent, ignore rules set in a test (per snapshot), and project ignore rules
//! scoped to snapshot globs (existing global rules become `**`).
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000001_config_file"
    }
}

const UP: &str = r"
-- The validated visualci.yml the build was created with; NULL when it had none.
ALTER TABLE builds ADD COLUMN config JSONB;
-- {json_paths: [...], text_patterns: [...]} set next to the assertion; they apply to this snapshot only.
ALTER TABLE snapshots ADD COLUMN ignore_rules JSONB NOT NULL DEFAULT '{}';
-- [{snapshots, json_paths, text_patterns}]
UPDATE projects SET ignore_rules = CASE
  WHEN jsonb_array_length(COALESCE(ignore_rules->'json_paths', '[]')) = 0
   AND jsonb_array_length(COALESCE(ignore_rules->'text_patterns', '[]')) = 0 THEN '[]'::jsonb
  ELSE jsonb_build_array(jsonb_build_object(
    'snapshots', '**',
    'json_paths', COALESCE(ignore_rules->'json_paths', '[]'),
    'text_patterns', COALESCE(ignore_rules->'text_patterns', '[]')))
  END;
ALTER TABLE projects ALTER COLUMN ignore_rules SET DEFAULT '[]';
";

const DOWN: &str = r"
UPDATE projects SET ignore_rules = jsonb_build_object(
  'json_paths', COALESCE((SELECT jsonb_agg(p) FROM jsonb_array_elements(ignore_rules) r,
                          jsonb_array_elements_text(r->'json_paths') p), '[]'),
  'text_patterns', COALESCE((SELECT jsonb_agg(p) FROM jsonb_array_elements(ignore_rules) r,
                             jsonb_array_elements_text(r->'text_patterns') p), '[]'));
ALTER TABLE projects ALTER COLUMN ignore_rules SET DEFAULT '{}';
ALTER TABLE snapshots DROP COLUMN ignore_rules;
ALTER TABLE builds DROP COLUMN config;
";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(UP).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(DOWN).await?;
        Ok(())
    }
}
