//! A merge queue entry's build waiting for review, on its pull request's comment. GitHub names each entry's branch after
//! its pull request (`gh-readonly-queue/main/pr-501-<commit>`), and the entry's build has no pull request of its own,
//! so it posted no comment: a queue group's builds waited unseen until the queue timed out and dropped every entry
//! (8 Dec 2026, builds #3297 and #3313-3316, three hours). Now the pull request's comment says its entry waits, with a
//! link.

use laravel::db;

use crate::domain::builds::stats;
use crate::models::{Build, Organization, Project};

/// The lines for a pull request's merge queue entries waiting for review, one per suite (its entry's newest build of
/// each), or none.
///
/// # Errors
/// On a database error.
pub async fn lines(project: &Project, org: &Organization, pr_number: i32) -> laravel::Result<Vec<String>> {
    let (project_id, pattern) = (project.id, format!("gh-readonly-queue/%/pr-{pr_number}-%"));
    let builds: Vec<Build> = db::query!(
        "SELECT DISTINCT ON (name) * FROM builds WHERE project_id = {project_id} AND mode = 'ci' \
           AND branch LIKE {pattern} ORDER BY name, id DESC"
    )
    .select_as()
    .await?;
    let mut out = Vec::new();
    for b in builds {
        if crate::domain::merge_queue::queued_pr(&b.branch) != Some(pr_number) || b.review_state != "pending" {
            continue;
        }
        let url = crate::http::api::builds::BuildResponse::new(&b, project, org).url;
        let suite = if b.name == "default" { String::new() } else { format!(" · {}", b.name) };
        let changes = stats(&b).changes();
        out.push(format!(
            "**Merge queue**{suite} · [build #{}]({url}) · {changes} {} · waiting for review: this pull request's \
             queue entry can't merge until someone reviews it.",
            b.number,
            if changes == 1 { "change" } else { "changes" },
        ));
    }
    Ok(out)
}

/// The comment with its merge queue entries' lines (`queue_notice`) after the suites, above the footer.
#[must_use]
pub fn with_queue(body: String, queue: &[String]) -> String {
    if queue.is_empty() {
        return body;
    }
    match body.rsplit_once("\n<sub>Updated as builds change") {
        Some((head, foot)) => format!("{head}\n{}\n\n<sub>Updated as builds change{foot}", queue.join("\n\n")),
        None => format!("{body}\n\n{}", queue.join("\n\n")),
    }
}
