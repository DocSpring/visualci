//! What a snapshot page and get_snapshot say about a render beyond its pages: its warning, and for an encrypted PDF
//! compared by its structure, what changed from its base (sc-10569), so a reviewer doesn't approve or reject blind.

use laravel::db;
use serde_json::{Value, json};
use visualci_core::pdf::Structure;

/// Said when a changed encrypted PDF's structures can't be compared: the base was rendered before renders kept them.
pub const UNKNOWN: &str = "VisualCI can't say what changed: the baseline was rendered before VisualCI kept the structure \
                           of encrypted PDFs. Approving it keeps the structure from now on.";

/// Put the render's warning into `body` as `warning` (drawn, but not quite as the PDF is written, sc-10019; or
/// encrypted, sc-10424), and for a changed encrypted PDF, `structure_changes`: one line per difference from the base's
/// structure, page by page.
///
/// # Errors
/// On a database error.
pub async fn show(
    render_id: Option<i64>,
    base_snapshot_id: Option<i64>,
    state: &str,
    body: &mut Value,
) -> laravel::Result<()> {
    let Some(render_id) = render_id else { return Ok(()) };
    let base = base_snapshot_id.unwrap_or(0);
    let Some(row) = db::query!(
        "SELECT r.warning, r.structure::text AS head, br.structure::text AS base FROM renders r \
         LEFT JOIN snapshots b ON b.id = {base} LEFT JOIN renders br ON br.id = b.render_id \
         WHERE r.id = {render_id}"
    )
    .select_one()
    .await?
    else {
        return Ok(());
    };
    let Some(warning) = row.try_get::<Option<String>>("warning")? else { return Ok(()) };
    if state == "changed" && warning.contains("compared by its structure") {
        let parse = |column: &str| -> laravel::Result<Option<Structure>> {
            Ok(row.try_get::<Option<String>>(column)?.and_then(|s| serde_json::from_str(&s).ok()))
        };
        body["structure_changes"] = json!(changes(parse("base")?.as_ref(), parse("head")?.as_ref()));
    }
    body["warning"] = json!(warning);
    Ok(())
}

/// The differences between a changed encrypted PDF's base and head structures, or why there are none to show.
fn changes(base: Option<&Structure>, head: Option<&Structure>) -> Vec<String> {
    match (base, head) {
        (Some(base), Some(head)) => {
            let changes = visualci_core::pdf::structure_changes(base, head);
            if changes.is_empty() { vec!["Something past the first 2,000 pages changed".to_string()] } else { changes }
        }
        _ => vec![UNKNOWN.to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use visualci_core::pdf::StructurePage;

    fn structure(width: f64) -> Structure {
        Structure {
            pages: vec![StructurePage { width, height: 792.0, content_length: 10, hash: format!("{width}") }],
            settings: "s".into(),
        }
    }

    #[test]
    fn a_changed_structure_is_listed_and_a_missing_one_explained() {
        assert_eq!(
            changes(Some(&structure(612.0)), Some(&structure(595.0))),
            vec!["Page 1: 612 × 792 pt → 595 × 792 pt"]
        );
        assert_eq!(changes(None, Some(&structure(595.0))), vec![UNKNOWN]);
    }
}
