//! The screenshots dataset's page exceptions (sc-11441).

use laravel::db;

/// One also accepted version and one ignored change on acme/web, from PR #42's changed pages, so the project
/// settings' "Also accepted versions" and "Ignored changes" sections is in the screenshots (sc-11441).
pub(super) async fn seed(web_id: i64, ada_id: i64) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO variants (project_id, name, platform, page_index, image, created_by, created_at, updated_at)
         SELECT {web_id}, s.name, s.platform, COALESCE(p.head_index, 0), p.head_image, {ada_id},
           timestamptz '2026-11-20 13:00:00+00', timestamptz '2026-11-20 13:00:00+00'
         FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id JOIN builds b ON b.id = s.build_id
         WHERE b.project_id = {web_id} AND s.name = 'dashboard/1440-light' AND p.op = 'changed'
           AND p.head_image IS NOT NULL
         ORDER BY p.id LIMIT 1"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO ignored_changes (project_id, name, platform, fingerprint, page_index, diff_id, created_by,
           created_at, updated_at)
         SELECT {web_id}, s.name, s.platform, d.fingerprint, COALESCE(p.head_index, 0), d.id, {ada_id},
           timestamptz '2026-11-20 14:00:00+00', timestamptz '2026-11-20 14:00:00+00'
         FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id JOIN builds b ON b.id = s.build_id
           JOIN diffs d ON d.id = p.diff_id
         WHERE b.project_id = {web_id} AND s.name = 'receipt.pdf' AND d.fingerprint IS NOT NULL
         ORDER BY p.id LIMIT 1"
    )
    .insert()
    .await?;
    Ok(())
}
