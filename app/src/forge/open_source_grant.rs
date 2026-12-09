//! Staff grants of open source (the admin MCP's `set_open_source_granted`). The licence check counts only licence texts
//! it can read word for word, or a few fixed shapes around them (`super::licence_*`): free sentences could add terms.
//! A project whose licence is prose a person has read and judged (zint's LICENSE: BSD for the library, GPL for the
//! frontends, with conditions about attribution and the manual's spelling) is granted by staff with a reason. It counts
//! while its repository is public, every check keeps it ([`apply`]), and staff withdrawal (`open_source_withdrawn`)
//! still wins (`domain::credits::counts_as_open_source`).

use laravel::db;

use super::open_source::Status;

/// What a check found, with the project's grant: a public repository with a grant counts, whatever its licence file
/// says. A private one never does.
///
/// # Errors
/// On a database error.
pub async fn apply(project_id: i64, status: &Status) -> laravel::Result<Status> {
    let reason: Option<String> =
        db::query!("SELECT open_source_granted_reason FROM projects WHERE id = {project_id}").scalar().await?.flatten();
    Ok(with_grant(status, reason.as_deref()))
}

/// [`apply`]'s rule, for a grant's reason.
#[must_use]
pub fn with_grant(status: &Status, reason: Option<&str>) -> Status {
    match reason {
        Some(reason) if status.repository_public && !status.open_source => {
            Status { repository_public: true, open_source: true, note: granted_note(reason) }
        }
        _ => status.clone(),
    }
}

fn granted_note(reason: &str) -> String {
    format!("Public, counted as open source by VisualCI staff: {}", reason.trim())
}

/// Grant a project open source (`reason`), or take a grant back (`None`), as staff member `by`. A grant counts at once
/// when the repository was public at its last check; taking one back checks the repository again in a queued job.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn set(project_id: i64, reason: Option<&str>, by: Option<i64>) -> laravel::Result<()> {
    match reason.map(str::trim) {
        Some(reason) => {
            let note = granted_note(reason);
            db::query!(
                "UPDATE projects SET open_source_granted_reason = {reason}, open_source_granted_by = {by}, \
                   open_source_granted_at = now(), \
                   open_source_note = CASE WHEN repository_public AND NOT open_source THEN {note} \
                     ELSE open_source_note END, \
                   open_source = open_source OR repository_public, updated_at = now() WHERE id = {project_id}"
            )
            .update()
            .await?;
        }
        None => {
            db::query!(
                "UPDATE projects SET open_source_granted_reason = NULL, open_source_granted_by = NULL, \
                   open_source_granted_at = NULL, updated_at = now() WHERE id = {project_id}"
            )
            .update()
            .await?;
            super::open_source_refresh::RefreshOpenSource { project_id }.dispatch().await?;
        }
    }
    Ok(())
}
