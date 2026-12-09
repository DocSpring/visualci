//! An ignored change belongs to one page (Nathan, 9 Dec 2026). It matched on the snapshot's name, platform and diff
//! fingerprint alone, so ignoring an area on page 1 of a PDF also ignored the same areas changing on any other page.
//! `page_index` is the page it was made on, and `diff_id` the diff it was made from: its areas and image, which the
//! project's settings show boxed, and the build page names it from.
//!
//! The rows from before weren't tied to a page. Each takes the page and diff of the first page of the project's same
//! snapshot whose diff had its fingerprint: where it was ignored. A row with none keeps page 0, where an image's only
//! page is; on a PDF that errs toward review, since the same change on another page shows again.
//!
//! The same change can now be ignored on two pages, so the old key (one per fingerprint) goes; the next migration
//! adds the key with the page, outside a transaction.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
-- squawk-ignore ban-drop-constraint
ALTER TABLE ignored_changes DROP CONSTRAINT ignored_changes_project_id_name_platform_fingerprint_key;
ALTER TABLE ignored_changes ADD COLUMN page_index integer NOT NULL DEFAULT 0;
ALTER TABLE ignored_changes ADD COLUMN diff_id bigint;
UPDATE ignored_changes ic SET page_index = first.page_index, diff_id = first.diff_id
FROM (
  SELECT DISTINCT ON (ic2.id) ic2.id, COALESCE(p.head_index, 0) AS page_index, p.diff_id
  FROM ignored_changes ic2
  JOIN builds b ON b.project_id = ic2.project_id
  JOIN snapshots s ON s.build_id = b.id AND s.name = ic2.name AND s.platform = ic2.platform
  JOIN snapshot_pages p ON p.snapshot_id = s.id
  JOIN diffs d ON d.id = p.diff_id AND d.fingerprint = ic2.fingerprint
  ORDER BY ic2.id, p.id
) first
WHERE ic.id = first.id;
";
