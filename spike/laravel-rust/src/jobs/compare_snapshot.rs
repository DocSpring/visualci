//! A compare job on Laravel's queue: normalizes both sides with VisualCI's own crates, stores the text once by hash,
//! writes a page row only when something changed, and sets the snapshot's state.

use laravel::db;
use laravel::queue::{Queueable, job};
use snapshot_diff::Format;

use crate::models::Snapshot;

#[derive(Queueable)]
pub struct CompareSnapshot {
    pub snapshot: Snapshot,
    pub base: String,
    pub head: String,
}

#[job(name = "snapshots.compare")]
impl CompareSnapshot {
    async fn handle(self) -> laravel::Result<()> {
        let rules = Default::default();
        let base = snapshot_diff::normalize(Format::Json, &self.base, &rules).text;
        let head = snapshot_diff::normalize(Format::Json, &self.head, &rules).text;
        let changed = visualci_core::text::page_diff(&base, &head, 0).iter().any(|l| l.tag != " ");
        let id = self.snapshot.id;
        let state = if changed { "changed" } else { "unchanged" };
        if changed {
            let (base_sha, head_sha) = (visualci_core::sha256_hex(base.as_bytes()), visualci_core::sha256_hex(head.as_bytes()));
            db::query!(
                "INSERT INTO texts (sha256, body) VALUES ({base_sha}, {base}), ({head_sha}, {head}) ON CONFLICT DO NOTHING"
            )
            .insert()
            .await?;
            db::query!(
                "INSERT INTO snapshot_pages (snapshot_id, position, op, state, base_text_sha, head_text_sha) \
                 VALUES ({id}, 0, 'changed', 'changed', {base_sha}, {head_sha})"
            )
            .insert()
            .await?;
        }
        db::query!("UPDATE snapshots SET state = {state}, updated_at = now() WHERE id = {id}").update().await?;
        Ok(())
    }
}
