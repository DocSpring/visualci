//! A newcomer's next step, by email (annoyance inventory row 23): an organization that linked projects a day ago and
//! has had no build in any of them gets one email to its admins, naming them and saying how a first build happens. The
//! team hears about the same organization after two hours (`onboarding`); this reaches the people who stopped, without
//! anyone writing to them by hand. Once per organization (the outbox's dedupe key), only for organizations with a
//! member outside VisualCI's team, and only within three days of the first project, so older organizations never get
//! it. Run by [`super::DeliverEmails`] before each delivery, so a failure here fails the emails heartbeat.

use laravel::db;

use super::{Kind, To, queue};

/// `web, api and docs`, or `web, api, docs and 4 more`.
#[must_use]
pub fn listed(names: &[String], more: i64) -> String {
    match (names, more) {
        ([], _) => String::new(),
        ([one], 0) => one.clone(),
        (all, 0) => format!("{} and {}", all[..all.len() - 1].join(", "), all[all.len() - 1]),
        (all, more) => format!("{} and {more} more", all.join(", ")),
    }
}

/// Queue the email for every organization due one (naming its first five projects). Returns how many emails were queued.
///
/// # Errors
/// On a database error.
pub async fn queue_due() -> laravel::Result<usize> {
    let due = db::query!(
        "WITH outside AS (SELECT o.id FROM organizations o WHERE o.slug <> 'visualci' AND EXISTS ( \
           SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id \
           WHERE m.organization_id = o.id AND NOT u.staff AND u.email <> 'demo@visualci.com')) \
         SELECT p.organization_id AS id, \
           array_to_string((array_agg(p.slug ORDER BY p.created_at, p.id))[1:5], ',') AS names, \
           count(*) AS projects \
         FROM projects p JOIN outside o ON o.id = p.organization_id \
         WHERE p.deleted_at IS NULL \
         GROUP BY p.organization_id \
         HAVING min(p.created_at) < now() - interval '24 hours' AND min(p.created_at) > now() - interval '3 days' \
           AND NOT EXISTS (SELECT 1 FROM builds b JOIN projects p2 ON p2.id = b.project_id \
                           WHERE p2.organization_id = p.organization_id)"
    )
    .select()
    .await?;
    let mut queued = 0;
    for row in &due {
        let id: i64 = row.try_get("id")?;
        let names: String = row.try_get("names")?;
        let count: i64 = row.try_get("projects")?;
        let projects: Vec<String> = names.split(',').map(str::to_string).collect();
        let more = count - projects.len() as i64;
        let kind = Kind::FirstBuildWaiting { projects, more };
        queued += queue(&kind, To::Admins(id), Some(id), &format!("{}:{id}", kind.name())).await?;
    }
    Ok(queued)
}

#[cfg(test)]
mod tests {
    use super::listed;

    #[test]
    fn names_a_few_projects_then_counts_the_rest() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert_eq!(listed(&s(&["web"]), 0), "web");
        assert_eq!(listed(&s(&["web", "api"]), 0), "web and api");
        assert_eq!(listed(&s(&["web", "api", "docs"]), 0), "web, api and docs");
        assert_eq!(listed(&s(&["a", "b", "c", "d", "e"]), 4), "a, b, c, d, e and 4 more");
    }
}
