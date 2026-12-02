use loco_rs::prelude::*;

pub use super::_entities::reviews::{self, ActiveModel, Entity, Model};

impl ActiveModelBehavior for ActiveModel {}

/// Who made a review, as people read it after "Approved by" or "Rejected by": the person in the web app ("Ada
/// Lovelace"), the agent for its person ("Claude Code for Ada Lovelace"), or a project token ("a project token
/// (GitHub Actions)"). VisualCI is mostly used by agents, so an agent's review never reads as the person's own.
#[must_use]
pub fn by(
    source: &str,
    client: Option<&str>,
    agent: Option<&str>,
    token: Option<&str>,
    person: Option<&str>,
) -> String {
    let person = person.unwrap_or("someone");
    let agent_name = client.or(agent).map(str::trim).filter(|a| !a.is_empty());
    match source {
        "web" => person.to_string(),
        "oauth" => format!("{} for {person}", agent_name.unwrap_or("an agent")),
        "personal_token" => match token {
            Some(t) => format!("{} for {person} (token “{t}”)", agent_name.unwrap_or("an agent")),
            None => format!("{} for {person}", agent_name.unwrap_or("an agent")),
        },
        _ => match (agent_name, token) {
            (Some(a), Some(t)) => format!("{a} with a project token ({t})"),
            (None, Some(t)) => format!("a project token ({t})"),
            (Some(a), None) => format!("{a} with a project token"),
            (None, None) => "a project token".to_string(),
        },
    }
}

/// One review as it's shown: what, by whom ([`by`]), the reviewer's note, how many snapshots and when.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Shown {
    pub action: String,
    pub by: String,
    pub note: Option<String>,
    pub snapshots: usize,
    pub created_at: String,
}

/// A build's reviews, newest first, at most `limit`.
///
/// # Errors
/// On a database error.
pub async fn shown(db: &impl ConnectionTrait, build_id: i64, limit: u64) -> ModelResult<Vec<Shown>> {
    use super::_entities::users;
    let rows = Entity::find()
        .filter(reviews::Column::BuildId.eq(build_id))
        .order_by_desc(reviews::Column::Id)
        .limit(limit)
        .find_also_related(users::Entity)
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(r, u)| Shown {
            by: r.by(u.as_ref().map(|u| u.name.as_str())),
            action: r.action,
            note: r.note,
            snapshots: r.snapshot_ids.len(),
            created_at: r.created_at.to_rfc3339(),
        })
        .collect())
}

impl Shown {
    /// "approved by Claude Code for Ada Lovelace", for a status line.
    #[must_use]
    pub fn line(&self) -> String {
        let done = if self.action == "reject" { "rejected" } else { "approved" };
        format!("{done} by {}", self.by)
    }
}

impl Model {
    /// "Claude Code for Ada Lovelace": see [`by`].
    #[must_use]
    pub fn by(&self, person: Option<&str>) -> String {
        by(&self.source, self.client_name.as_deref(), self.agent.as_deref(), self.token_name.as_deref(), person)
    }
}

#[cfg(test)]
mod tests {
    use super::by;

    #[test]
    fn says_who_and_through_what() {
        assert_eq!(by("web", None, None, None, Some("Ada")), "Ada");
        assert_eq!(by("oauth", Some("Claude Code"), Some("claude-code 2.1"), None, Some("Ada")), "Claude Code for Ada");
        assert_eq!(
            by("personal_token", None, Some("codex 1.0"), Some("laptop"), Some("Ada")),
            "codex 1.0 for Ada (token “laptop”)"
        );
        assert_eq!(by("personal_token", None, None, None, Some("Ada")), "an agent for Ada");
        assert_eq!(by("project_token", None, None, Some("GitHub Actions"), None), "a project token (GitHub Actions)");
        assert_eq!(
            by("project_token", None, Some("claude-code 2.1"), Some("CI"), None),
            "claude-code 2.1 with a project token (CI)"
        );
    }
}
