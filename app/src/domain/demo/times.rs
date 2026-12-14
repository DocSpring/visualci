//! The seed's fixed ids and times: what makes every screenshot the same from one run to the next.

use laravel::db;

/// Every UUID, token prefix and timestamp the pages show. A person's, an organization's, a project's and a build's UUID
/// come from what names it (an email, a slug, a build's number), never its row id, so a seed added for one screenshot
/// doesn't change the UUIDs others show (a Codeberg webhook's URL has its project's). The rest go by the row's id
/// (ids are fixed in a fresh database).
/// `spread_until`: the last build whose time is spread over the afternoon; later ones are seeded for shots of their own.
pub(super) async fn fix_ids_and_times(spread_until: i64) -> laravel::Result<()> {
    db::query!(
        "UPDATE users SET pid = md5('users:' || email)::uuid;
         UPDATE organizations SET pid = md5('organizations:' || slug)::uuid;
         UPDATE projects p SET pid = md5('projects:' || o.slug || '/' || p.slug \
           || CASE WHEN p.deleted_at IS NULL THEN '' ELSE ':' || p.id END)::uuid \
           FROM organizations o WHERE o.id = p.organization_id;
         UPDATE builds b SET pid = md5('builds:' || p.pid || '#' || b.number)::uuid FROM projects p WHERE p.id = b.project_id;
         UPDATE snapshots SET pid = md5('snapshots:' || id)::uuid;
         UPDATE users SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE organizations SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE projects SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE memberships SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE blobs SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE renders SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE diffs SET created_at = timestamptz '2026-10-21 09:00:00+00', updated_at = timestamptz '2026-10-21 09:00:00+00';
         UPDATE blobs SET uploaded_at = created_at;
         UPDATE builds SET created_at = timestamptz '2026-11-20 09:00:00+00' + (id - 1) * interval '1 hour', \
           finalized_at = timestamptz '2026-11-20 09:00:00+00' + (id - 1) * interval '1 hour' + interval '2 minutes', \
           completed_at = timestamptz '2026-11-20 09:00:00+00' + (id - 1) * interval '1 hour' + interval '3 minutes', \
           updated_at = timestamptz '2026-11-20 09:00:00+00' + (id - 1) * interval '1 hour' + interval '3 minutes';"
    )
    .unprepared()
    .await?;
    // The builds after web's six (the merge queue's, invoices, blog), up to `spread_until`, spread evenly by position
    // over 14:00-14:55, so however many there are they're all before the screenshots' clock (15:00): an hour apart, the
    // failed invoices build read 'in 1 hour'
    db::query!(
        "UPDATE builds b SET created_at = o.at, finalized_at = o.at + interval '2 minutes', \
           completed_at = o.at + interval '3 minutes', updated_at = o.at + interval '3 minutes' \
         FROM (SELECT id, timestamptz '2026-11-20 14:00:00+00' + (row_number() OVER (ORDER BY id)) \
           * (interval '55 minutes' / COUNT(*) OVER ()) AS at FROM builds WHERE id > 6 AND id <= {spread_until}) o \
         WHERE o.id = b.id"
    )
    .update()
    .await?;
    // Builds seeded after it, for shots of their own: a second apart from 14:56, so adding one never moves another
    // shot's times
    db::query!(
        "UPDATE builds b SET created_at = o.at, finalized_at = o.at + interval '1 second', \
           completed_at = o.at + interval '2 seconds', updated_at = o.at + interval '2 seconds' \
         FROM (SELECT id, timestamptz '2026-11-20 14:56:00+00' \
           + (row_number() OVER (ORDER BY id)) * interval '1 second' AS at FROM builds WHERE id > {spread_until}) o \
         WHERE o.id = b.id"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE snapshots s SET created_at = b.created_at, updated_at = b.completed_at FROM builds b WHERE b.id = s.build_id;
         UPDATE snapshot_pages p SET created_at = s.created_at, updated_at = s.updated_at FROM snapshots s \
           WHERE s.id = p.snapshot_id;
         UPDATE reviews r SET created_at = b.completed_at + interval '20 minutes', \
           updated_at = b.completed_at + interval '20 minutes' FROM builds b WHERE b.id = r.build_id;
         UPDATE comment_threads t SET pid = md5('comment_threads:' || t.id)::uuid, \
           created_at = b.completed_at + interval '1 minute', updated_at = b.completed_at + interval '1 minute' \
           FROM builds b WHERE b.id = t.build_id;
         UPDATE comments c SET pid = md5('comments:' || c.id)::uuid, created_at = t.created_at, \
           updated_at = t.created_at FROM comment_threads t WHERE t.id = c.thread_id;
         UPDATE credit_transactions SET created_at = timestamptz '2026-11-15 09:00:00+00' + id * interval '1 minute', \
           updated_at = timestamptz '2026-11-15 09:00:00+00' + id * interval '1 minute';
         UPDATE credit_transactions c SET created_at = b.completed_at, updated_at = b.completed_at \
           FROM builds b WHERE c.kind = 'build' AND c.build_id = b.id;
         UPDATE project_tokens SET token_prefix = 'vci_' || substr(md5('project_tokens:' || id), 1, 6), \
           created_at = timestamptz '2026-10-31 09:00:00+00', updated_at = timestamptz '2026-10-31 09:00:00+00', \
           last_used_at = timestamptz '2026-11-20 13:00:00+00';
         UPDATE user_tokens SET token_prefix = 'vcu_' || substr(md5('user_tokens:' || id), 1, 6), \
           created_at = timestamptz '2026-10-31 09:00:00+00', updated_at = timestamptz '2026-10-31 09:00:00+00', \
           last_used_at = timestamptz '2026-11-20 13:00:00+00';"
    )
    .unprepared()
    .await?;
    Ok(())
}
