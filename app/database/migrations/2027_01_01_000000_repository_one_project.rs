//! A repository has one project (sc-11535): two link requests at once could both pass `forge::link`'s check, and
//! two projects on one repository post the same check names on each commit. A unique index on the live projects'
//! (forge, repository_id), built with `CREATE UNIQUE INDEX CONCURRENTLY` outside a transaction so linking goes on
//! meanwhile. A build that fails part-way leaves an invalid index that enforces nothing, so a run again drops it first
//! rather than skipping it. Two live projects already sharing a repository stop the migration, named, rather than one
//! being picked: which keeps it is a person's decision.

use laravel::db::AnyConnection;

const NO_DUPLICATES: &str = r"
DO $$
DECLARE shared text;
BEGIN
  SELECT string_agg(forge || ' repository ' || repository_id || ': projects ' || ids, '; ') INTO shared
  FROM (SELECT forge, repository_id, string_agg(id::text, ', ' ORDER BY id) AS ids FROM projects
        WHERE repository_id IS NOT NULL AND deleted_at IS NULL
        GROUP BY forge, repository_id HAVING count(*) > 1) d;
  IF shared IS NOT NULL THEN
    RAISE EXCEPTION 'live projects share a repository, so it can''t have one project: unlink all but one, then migrate again (%)', shared;
  END IF;
END $$;
";

const DROP_PART_BUILT: &str = r"
-- squawk-ignore require-lock-timeout
DROP INDEX CONCURRENTLY IF EXISTS projects_repository_id_live;
";

const KEY: &str = r"
-- squawk-ignore require-lock-timeout
CREATE UNIQUE INDEX CONCURRENTLY IF NOT EXISTS projects_repository_id_live
  ON projects USING btree (forge, repository_id) WHERE repository_id IS NOT NULL AND deleted_at IS NULL;
";

pub async fn migrate(db: &AnyConnection) -> laravel::Result<()> {
    db.query(NO_DUPLICATES).unprepared().await?;
    db.query(DROP_PART_BUILT).unprepared().await?;
    db.query(KEY).unprepared().await?;
    Ok(())
}
