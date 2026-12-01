//! Invitations to an organization by email or forge login, for people the forge doesn't give access (see "Access
//! and forges" in docs/design.md). A pending invitation is accepted when someone signs in with that verified email or
//! forge login (`access::accept_invitations`).

use loco_rs::prelude::*;

pub use super::_entities::invitations::{self, ActiveModel, Entity, Model};
use super::memberships::Role;
use crate::forge::ForgeKind;

impl ActiveModelBehavior for ActiveModel {}

/// Who an invitation is for: an email address, or a login on a forge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invitee {
    Email(String),
    Login(ForgeKind, String),
}

impl Invitee {
    /// `someone@example.com`, `@octocat` or `octocat` (a GitHub login).
    ///
    /// # Errors
    /// A message when it's neither.
    pub fn parse(input: &str) -> Result<Self, String> {
        let s = input.trim();
        if s.contains('@') && !s.starts_with('@') {
            let (local, domain) = s.split_once('@').unwrap_or_default();
            if local.is_empty() || !domain.contains('.') || s.contains(char::is_whitespace) {
                return Err(format!("{s:?} isn't an email address"));
            }
            return Ok(Self::Email(s.to_lowercase()));
        }
        let login = s.trim_start_matches('@');
        let valid = !login.is_empty()
            && login.len() <= 39
            && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !login.starts_with('-');
        if valid {
            Ok(Self::Login(ForgeKind::Github, login.to_string()))
        } else {
            Err(format!("{s:?} isn't an email address or GitHub login"))
        }
    }
}

impl Model {
    /// Who it's for, as people read it: `someone@example.com` or `@octocat (GitHub)`.
    #[must_use]
    pub fn invitee(&self) -> String {
        match (&self.email, &self.login, self.forge.as_deref().and_then(ForgeKind::parse)) {
            (Some(e), _, _) => e.clone(),
            (_, Some(l), Some(f)) => format!("@{l} ({})", f.label()),
            (_, Some(l), None) => format!("@{l}"),
            _ => String::new(),
        }
    }

    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.pid, "invitee": self.invitee(), "email": self.email, "forge": self.forge, "login": self.login,
            "role": self.role, "created_at": self.created_at.to_rfc3339(),
        })
    }

    /// Invite someone, or change the role of their pending invitation.
    ///
    /// # Errors
    /// On a database error.
    pub async fn invite(
        db: &impl ConnectionTrait,
        organization_id: i64,
        invitee: &Invitee,
        role: Role,
        invited_by: i64,
    ) -> ModelResult<Self> {
        let mut q = Entity::find()
            .filter(invitations::Column::OrganizationId.eq(organization_id))
            .filter(invitations::Column::AcceptedAt.is_null());
        q = match invitee {
            Invitee::Email(e) => q.filter(sea_orm::sea_query::Expr::cust_with_values("lower(email) = $1", [e.clone()])),
            Invitee::Login(f, l) => q
                .filter(invitations::Column::Forge.eq(f.as_str()))
                .filter(sea_orm::sea_query::Expr::cust_with_values("lower(login) = $1", [l.to_lowercase()])),
        };
        if let Some(existing) = q.one(db).await? {
            let mut a = existing.into_active_model();
            a.role = Set(role.as_str().to_string());
            return Ok(a.update(db).await?);
        }
        let (email, forge, login) = match invitee {
            Invitee::Email(e) => (Some(e.clone()), None, None),
            Invitee::Login(f, l) => (None, Some(f.as_str().to_string()), Some(l.clone())),
        };
        Ok(ActiveModel {
            pid: Set(Uuid::new_v4()),
            organization_id: Set(organization_id),
            email: Set(email),
            forge: Set(forge),
            login: Set(login),
            role: Set(role.as_str().to_string()),
            invited_by: Set(Some(invited_by)),
            ..Default::default()
        }
        .insert(db)
        .await?)
    }

    /// An organization's pending invitations, newest first.
    ///
    /// # Errors
    /// On a database error.
    pub async fn pending(db: &impl ConnectionTrait, organization_id: i64) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .filter(invitations::Column::OrganizationId.eq(organization_id))
            .filter(invitations::Column::AcceptedAt.is_null())
            .order_by_desc(invitations::Column::Id)
            .all(db)
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_invitees() {
        assert_eq!(Invitee::parse(" Ann@Example.com "), Ok(Invitee::Email("ann@example.com".into())));
        assert_eq!(Invitee::parse("@octo-cat"), Ok(Invitee::Login(ForgeKind::Github, "octo-cat".into())));
        assert_eq!(Invitee::parse("octocat"), Ok(Invitee::Login(ForgeKind::Github, "octocat".into())));
        for bad in ["", "@", "a@b", "two words", "-x", "a b@c.com"] {
            assert!(Invitee::parse(bad).is_err(), "{bad}");
        }
    }
}
