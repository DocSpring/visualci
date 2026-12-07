//! Where a snapshot's new version was already approved, for the reviewer's hint ([`approved_elsewhere`]).

use std::collections::HashMap;

use laravel::db;

/// Where a snapshot's new version was already approved: the same name and platform, the same content (its
/// fingerprint), approved in a review in another build of the suite, on another branch or on this one (an earlier run
/// before a rebase), and not rejected since in a later build of that branch. A hint for the reviewer: it approves
/// nothing. On its own branch a CI build carries such an approval itself when the reviewer saw exactly that change
/// (`super::carried_approvals`); the hint covers the rest.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ApprovedElsewhere {
    pub branch: String,
    pub pr_number: Option<i32>,
    /// The build it was approved in, and the snapshot there.
    pub build: i32,
    pub snapshot_id: laravel::str::Uuid,
    /// Who approved it ("Claude Code for Ada Lovelace").
    pub approved_by: Option<String>,
    pub approved_at: String,
}

/// For a build's changed and added snapshots, and those that passed by matching an approval elsewhere, the newest
/// matching approval in another build of the suite (any branch, this one included), by snapshot id. Changes are always
/// the build's own rows.
///
/// # Errors
/// On a database error.
pub async fn approved_elsewhere(build_id: i64) -> laravel::Result<HashMap<i64, ApprovedElsewhere>> {
    let rows = db::query!(
        "SELECT DISTINCT ON (s.id) s.id AS snapshot_id, bl.branch, b2.pr_number, b2.number, s2.pid AS other, \
           u.name AS approver, r.source, r.client_name, r.agent, r.token_name, bl.created_at \
         FROM snapshots s \
         JOIN builds b ON b.id = s.build_id \
         JOIN baselines bl ON bl.project_id = b.project_id AND bl.build_name = b.name AND bl.name = s.name \
           AND bl.platform = s.platform \
           AND bl.approval = 'review' AND bl.build_id <> b.id AND bl.snapshot_id IS NOT NULL \
         JOIN snapshots s2 ON s2.id = bl.snapshot_id AND s2.source_fingerprint = s.source_fingerprint \
           AND s.source_fingerprint <> '' \
         JOIN builds b2 ON b2.id = bl.build_id \
         LEFT JOIN users u ON u.id = bl.approved_by \
         LEFT JOIN reviews r ON r.id = bl.review_id \
         WHERE s.build_id = {build_id} AND (s.state IN ('changed', 'added') \
           OR EXISTS (SELECT 1 FROM snapshot_pages p WHERE p.snapshot_id = s.id AND p.state = 'variant')) \
           AND NOT EXISTS ( \
             SELECT 1 FROM snapshots s3 JOIN builds b3 ON b3.id = s3.build_id \
               JOIN reviews r3 ON r3.build_id = b3.id AND r3.action = 'reject' \
                 AND r3.snapshot_ids @> jsonb_build_array(s3.id) \
             WHERE b3.project_id = b.project_id AND b3.name = b.name AND b3.branch = bl.branch \
               AND s3.name = s.name AND s3.platform = s.platform \
               AND s3.source_fingerprint = s.source_fingerprint AND s3.review = 'rejected' \
               AND r3.created_at > bl.created_at) \
         ORDER BY s.id, bl.created_at DESC"
    )
    .select()
    .await?;
    let mut out = HashMap::new();
    for r in rows {
        let at: laravel::time::Timestamp = r.try_get("created_at")?;
        let person: Option<String> = r.try_get("approver")?;
        let approved_by = match r.try_get::<Option<String>>("source")? {
            Some(source) => Some(crate::domain::reviews::by(
                &source,
                r.try_get::<Option<String>>("client_name")?.as_deref(),
                r.try_get::<Option<String>>("agent")?.as_deref(),
                r.try_get::<Option<String>>("token_name")?.as_deref(),
                person.as_deref(),
            )),
            None => person,
        };
        out.insert(
            r.try_get::<i64>("snapshot_id")?,
            ApprovedElsewhere {
                branch: r.try_get("branch")?,
                pr_number: r.try_get("pr_number")?,
                build: r.try_get("number")?,
                snapshot_id: r.try_get("other")?,
                approved_by,
                approved_at: at.to_string(),
            },
        );
    }
    Ok(out)
}
