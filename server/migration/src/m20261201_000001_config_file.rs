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
-- Anything that isn't an array (missing, null, a string) counts as no rules.
UPDATE projects SET ignore_rules = CASE
  WHEN jsonb_typeof(ignore_rules) <> 'object' THEN '[]'::jsonb
  WHEN (CASE WHEN jsonb_typeof(ignore_rules->'json_paths') = 'array'
             THEN jsonb_array_length(ignore_rules->'json_paths') ELSE 0 END) = 0
   AND (CASE WHEN jsonb_typeof(ignore_rules->'text_patterns') = 'array'
             THEN jsonb_array_length(ignore_rules->'text_patterns') ELSE 0 END) = 0 THEN '[]'::jsonb
  ELSE jsonb_build_array(jsonb_build_object(
    'snapshots', '**',
    'json_paths', CASE WHEN jsonb_typeof(ignore_rules->'json_paths') = 'array'
                       THEN ignore_rules->'json_paths' ELSE '[]'::jsonb END,
    'text_patterns', CASE WHEN jsonb_typeof(ignore_rules->'text_patterns') = 'array'
                          THEN ignore_rules->'text_patterns' ELSE '[]'::jsonb END))
  END;
ALTER TABLE projects ALTER COLUMN ignore_rules SET DEFAULT '[]';
";

// Down merges every scoped rule back into one global set, so a rule scoped to `api/**` applies to every snapshot again.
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
