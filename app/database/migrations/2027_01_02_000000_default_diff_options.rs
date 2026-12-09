//! A project's threshold and anti-aliasing setting, and an organization's threshold for new projects, may be unset:
//! unset means the default for the snapshot's kind (`domain::projects::diff_options`), 0.05 with anti-aliasing skipped
//! for a screenshot, exact for a PDF. New projects and organizations start unset. Existing rows keep their values,
//! (0, false) included, as their owners left them: no project's comparisons change under it.
//!
//! The columns keep their defaults (0 and false), so a row the previous version inserts during the deploy, which
//! leaves them out, is still a whole one; this version writes NULL explicitly where it means unset.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
-- squawk-ignore ban-drop-not-null
ALTER TABLE projects ALTER COLUMN threshold DROP NOT NULL, ALTER COLUMN ignore_anti_aliasing DROP NOT NULL;
-- squawk-ignore ban-drop-not-null
ALTER TABLE organizations ALTER COLUMN project_threshold DROP NOT NULL;
";
