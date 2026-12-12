//! The likely cause of an unstable snapshot (sc-12728): what two captures of the same commit that differed suggest,
//! from their pixels (`visualci_core::unstable_cause`), such as `image_not_loaded`. Null when the pixels don't say
//! clearly, or the snapshot isn't unstable. The values are the code's to keep: no CHECK constraint, so adding the
//! column takes no table scan.
//!
//! `effective_snapshots` lists its columns, so it's replaced with the new one added at the end; a row read from
//! another build (a sourced group) is never unstable.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE snapshots ADD COLUMN unstable_cause text;
CREATE OR REPLACE VIEW effective_snapshots AS
  SELECT
    s.id,
    s.group_key,
    s.pid,
    s.build_id,
    s.name,
    s.platform,
    s.kind,
    s.source_fingerprint,
    s.source_blob,
    s.render_id,
    s.engine,
    s.threshold,
    s.ignore_anti_aliasing,
    s.meta,
    s.state,
    s.base_snapshot_id,
    s.review,
    s.error,
    s.created_at,
    s.updated_at,
    s.carried_forward,
    s.format,
    s.ignore_rules,
    s.environment,
    s.matched_environment,
    s.baseline_id,
    s.matches_build_id,
    s.sourced,
    s.unstable,
    s.unstable_cause
  FROM snapshots s
  UNION ALL
  -- A sourced group's rows hold the same content as this build's would have: unchanged, compared with themselves.
  SELECT
    s.id,
    s.group_key,
    s.pid,
    g.build_id AS build_id,
    s.name,
    s.platform,
    s.kind,
    s.source_fingerprint,
    s.source_blob,
    s.render_id,
    s.engine,
    s.threshold,
    s.ignore_anti_aliasing,
    s.meta,
    'unchanged'::text AS state,
    s.id AS base_snapshot_id,
    NULL::text AS review,
    NULL::text AS error,
    s.created_at,
    s.updated_at,
    true AS carried_forward,
    s.format,
    s.ignore_rules,
    s.environment,
    NULL::text AS matched_environment,
    NULL::bigint AS baseline_id,
    NULL::bigint AS matches_build_id,
    true AS sourced,
    NULL::text AS unstable,
    NULL::text AS unstable_cause
  FROM build_groups g
  JOIN snapshots s ON s.build_id = g.source_build_id AND s.group_key = g.key
  -- A build's visualci.yml item is its own: never read from another build.
  WHERE g.source_build_id IS NOT NULL AND s.platform <> 'visualci';
";
