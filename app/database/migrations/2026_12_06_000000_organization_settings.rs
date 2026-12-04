//! The organization's settings page.
//!
//! `setup_shown` replaces `setup_dismissed_at`: whether an admin chose to show (`true`) or hide (`false`) the setup
//! checklist, or nobody has (`NULL`), when it shows until it's complete. A hidden one moves over as `false`.
//!
//! `project_threshold` and `project_comment_when_unchanged` are the settings a new project starts with (the projects
//! table's `threshold` and `comment_when_unchanged`, with the same defaults). Changing them leaves existing projects
//! as they are.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r#"
ALTER TABLE organizations ADD COLUMN setup_shown BOOLEAN;
UPDATE organizations SET setup_shown = false WHERE setup_dismissed_at IS NOT NULL;
ALTER TABLE organizations DROP COLUMN setup_dismissed_at;

ALTER TABLE organizations
    ADD COLUMN project_threshold DOUBLE PRECISION NOT NULL DEFAULT 0
        CHECK (project_threshold >= 0 AND project_threshold <= 1),
    ADD COLUMN project_comment_when_unchanged BOOLEAN NOT NULL DEFAULT false;
"#;
