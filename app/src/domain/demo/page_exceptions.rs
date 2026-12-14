//! The screenshots dataset's page exceptions (sc-11441).

use laravel::db;

use super::content::printed;
use super::content::{Screen, WEB_C2, screen, web_items};
use super::{Item, Seeder};
use crate::models::{Build, Project};

/// One also accepted version and one ignored change on acme/web, from PR #42's changed pages, so the project
/// settings' "Also accepted versions" and "Ignored changes" sections is in the screenshots (sc-11441).
pub(super) async fn seed(web_id: i64, ada_id: i64) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO variants (project_id, name, platform, page_index, image, build_id, snapshot_id, created_by,
           created_at, updated_at)
         SELECT {web_id}, s.name, s.platform, COALESCE(p.head_index, 0), p.head_image, b.id, s.id, {ada_id},
           timestamptz '2026-11-20 13:00:00+00', timestamptz '2026-11-20 13:00:00+00'
         FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id JOIN builds b ON b.id = s.build_id
         WHERE b.project_id = {web_id} AND s.name = 'dashboard/1440-light' AND p.op = 'changed'
           AND p.head_image IS NOT NULL
         ORDER BY p.id LIMIT 1"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO ignored_changes (project_id, name, platform, fingerprint, page_index, diff_id, build_id,
           snapshot_id, created_by, created_at, updated_at)
         SELECT {web_id}, s.name, s.platform, d.fingerprint, COALESCE(p.head_index, 0), d.id, b.id, s.id, {ada_id},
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

impl Seeder<'_> {
    /// For the screenshots: a later pull request's build whose receipt totals change the same way #42's did, so its
    /// page 2 matches the seeded ignored change and comes out ignored, naming who ignored it with Remove. Its third
    /// page is new, so the receipt still waits for review. After the other web builds, so their numbers stay.
    pub(super) async fn ignored_in_a_build(&self, web: &Project) -> laravel::Result<()> {
        let c = "f7a8b9c0d1e2f30415263748596a7b8c9d0e1f20";
        let items = vec![Item::Pdf { name: "receipt.pdf", pages: printed("Printed 3:40 PM", true) }];
        self.build(web, c, "receipt-totals", Some(45), &[WEB_C2], items).await?;
        Ok(())
    }

    /// For the screenshots: a pull request's build whose CI runner moved to a newer Ubuntu than its baseline's
    /// (`domain::runner_os`): the whole suite, with a few screens and the receipt drawn a little differently. Its
    /// warning says so. The builds of its base commit name ubuntu22.
    pub(super) async fn runner_os_changed(&self, web: &Project) -> laravel::Result<()> {
        let (web_id, old, new) = (web.id, "ubuntu22", "ubuntu24");
        db::query!(
            "UPDATE builds SET environment_info = environment_info || jsonb_build_object('image_os', {old}::TEXT) \
             WHERE project_id = {web_id} AND commit_sha = {WEB_C2}"
        )
        .update()
        .await?;
        let commit = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d";
        let at = super::At { commit, branch: "runner-upgrade", pr_number: Some(49), parents: &[WEB_C2] };
        // The whole suite, as main's build of its base sent it, drawn on the new OS: text a little wider on two
        // screens and in the receipt, a button drawn darker; everything else unchanged, nothing removed
        let mut items = web_items();
        let wider = |s: Screen| Screen { mark: 420, ..s };
        items[0] = Item::Image { name: "dashboard/1440-light", png: screen(720, 450, wider(Screen::default())) };
        items[2] = Item::Image {
            name: "settings/1440-light",
            png: screen(720, 450, Screen { cards: 2, button: [29, 78, 216], ..Screen::default() }),
        };
        items[3] = Item::Image {
            name: "signup/1440-light",
            png: screen(720, 450, wider(Screen { cards: 1, ..Screen::default() })),
        };
        let mut receipt = printed("Printed 9:14 AM", false);
        for page in &mut receipt {
            page.glyph = 7;
        }
        items[5] = Item::Pdf { name: "receipt.pdf", pages: receipt };
        let build = Box::pin(self.start(web, &at, items)).await?;
        let id = build.id;
        db::query!(
            "UPDATE builds SET environment_info = environment_info || jsonb_build_object('image_os', {new}::TEXT) \
             WHERE id = {id}"
        )
        .update()
        .await?;
        let build = Build::find_or_fail(id).await?;
        Box::pin(self.finish(build)).await?;
        Ok(())
    }
}

/// For the screenshots: a reviewer's agent rejected the receipt-totals build with a note (sc-11779), one build-level
/// thread, so its build page shows the note above the snapshots and "Resolve and approve".
pub(super) async fn review_note(web: &Project, reviewer: i64) -> laravel::Result<()> {
    let build = Build::query()
        .filter(Build::project_id.eq(web.id) & Build::branch.eq("receipt-totals"))
        .order_by(Build::id.desc())
        .first()
        .await?
        .ok_or_else(|| laravel::Error::msg("no receipt-totals build"))?;
    let author =
        crate::domain::comments::Author { user_id: Some(reviewer), by_agent: true, agent: Some("Claude Code".into()) };
    let body = "The receipt's new third page repeats the totals table. Drop it, or say why it's meant.";
    crate::domain::comments::start_on_build(&build, &author, body).await?.map_err(laravel::Error::msg)?;
    Ok(())
}
