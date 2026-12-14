//! The staff pages (`app/staff/*`): Radia, VisualCI staff, admin of Spanning, an organization of her own so no other
//! shot changes. Two people on the waitlist (one has signed up since: Grace's email) and two pieces of agents'
//! feedback (one emailed to support, one not yet). The sign-ups list is the seed's own people. Seeded last, with no
//! builds, so no other row's id moves.

use laravel::db;

use super::{seed_org, seed_user};

pub(super) async fn seed() -> laravel::Result<()> {
    let radia = seed_user("Radia Perlman", "radia@example.com", "radia").await?;
    let id = radia.id;
    db::query!("UPDATE users SET staff = true WHERE id = {id}").update().await?;
    seed_org("spanning", "Spanning", id).await?;
    db::query!(
        "INSERT INTO waitlist (forge, site, forge_user_id, login, name, email, source, created_at, updated_at) VALUES \
         ('github', 'github.com', '9001', 'grace-h', 'Grace Hopper', 'grace@example.com', 'web', \
           timestamptz '2026-11-18 10:00:00+00', timestamptz '2026-11-18 10:00:00+00'), \
         ('github', 'github.com', '9002', 'hamilton', 'Margaret Hamilton', NULL, 'mcp: Claude Code', \
           timestamptz '2026-11-20 12:30:00+00', timestamptz '2026-11-20 12:30:00+00')"
    )
    .insert()
    .await?;
    let ada: i64 =
        db::query!("SELECT id FROM users WHERE email = 'ada@example.com'").scalar().await?.unwrap_or_default();
    let web: i64 = db::query!(
        "SELECT p.id FROM projects p JOIN organizations o ON o.id = p.organization_id \
         WHERE o.slug = 'acme' AND p.slug = 'web'"
    )
    .scalar()
    .await?
    .unwrap_or_default();
    let (ada_account, web_account) = (format!("user:{ada}"), format!("project:{web}"));
    db::query!(
        "INSERT INTO feedback (pid, user_id, project_id, account, title, kind, description, impact, tool, suggestion, \
           channel, client, created_at, updated_at, notified_at) VALUES \
         (md5('feedback:1')::uuid, {ada}, NULL, {ada_account}, 'contact_sheet needs a page size', 'feature', \
           'The sheet of 40 screenshots came back at one width. A smaller tile would fit them on one screen.', \
           'Two extra calls per review', 'contact_sheet', 'Take a tile width', 'mcp', 'claude-code', \
           timestamptz '2026-11-20 11:00:00+00', timestamptz '2026-11-20 11:00:00+00', \
           timestamptz '2026-11-20 11:01:00+00'), \
         (md5('feedback:2')::uuid, NULL, {web}, {web_account}, 'Upload stopped at 413', 'bug', \
           'A 60 MB PDF was refused with 413 and no hint about the limit.', NULL, NULL, \
           'Say the size limit in the error', 'api', NULL, \
           timestamptz '2026-11-20 14:30:00+00', timestamptz '2026-11-20 14:30:00+00', NULL)"
    )
    .insert()
    .await?;
    Ok(())
}
