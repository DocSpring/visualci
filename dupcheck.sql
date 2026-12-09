BEGIN;
DROP INDEX IF EXISTS projects_repository_id_live;
INSERT INTO organizations (pid, slug, name, created_at, updated_at) VALUES (gen_random_uuid(),'dupcheck','d',now(),now());
INSERT INTO projects (pid, organization_id, slug, name, forge, repository_id, created_at, updated_at) SELECT gen_random_uuid(), id, s, s, 'github', '99', now(), now() FROM organizations, (VALUES ('a'),('b')) v(s) WHERE slug='dupcheck';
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
ROLLBACK;
