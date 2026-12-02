//! Invitations to an organization by email or forge login, for people the forge doesn't give access (see "Access
//! and forges" in docs/design.md). An invitation waits for its invitee to accept or decline it in the app, whether or
//! not they already have an account: nobody joins an organization, or shows up among its members, without saying so.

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
    /// Where an invitation's email goes: the address it names, or the address of the account a GitHub or gitlab.com
    /// login belongs to (none yet: no email).
    ///
    /// # Errors
    /// On a database error.
    pub async fn address(&self, db: &impl ConnectionTrait) -> ModelResult<Option<String>> {
        use super::_entities::{identities, users};
        Ok(match self {
            Self::Email(e) => Some(e.clone()),
            Self::Login(f, l) => {
                let identity = identities::Entity::find()
                    .filter(identities::Column::Forge.eq(f.as_str()))
                    .filter(identities::Column::Site.eq(""))
                    .filter(sea_orm::sea_query::Expr::cust_with_values("lower(login) = $1", [l.to_lowercase()]))
                    .one(db)
                    .await?;
                match identity {
                    Some(i) => users::Entity::find_by_id(i.user_id).one(db).await?.map(|u| u.email),
                    None => None,
                }
            }
        })
    }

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

/// Invitation emails an organization may send in a day, and one address may receive from all organizations: inviting,
/// withdrawing and inviting again would otherwise send mail without end, from VisualCI's own domain.
pub const DAILY_PER_ORGANIZATION: i64 = 50;
pub const DAILY_PER_RECIPIENT: i64 = 3;

/// `Err(message)` when an invitation to `address` from organization `organization_id` would go over a daily limit.
///
/// # Errors
/// On a database error.
pub async fn may_send(
    db: &impl ConnectionTrait,
    organization_id: i64,
    address: Option<&str>,
) -> ModelResult<Result<(), String>> {
    use sea_orm::{DbBackend, Statement};
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT \
               (SELECT COUNT(*) FROM emails WHERE kind = 'invited' AND organization_id = $1 \
                  AND created_at > now() - interval '24 hours')::BIGINT AS org, \
               (SELECT COUNT(*) FROM emails WHERE kind = 'invited' AND lower(recipient) = lower($2) \
                  AND created_at > now() - interval '24 hours')::BIGINT AS recipient",
            [organization_id.into(), address.unwrap_or("").into()],
        ))
        .await?;
    let get = |name: &str| -> i64 { row.as_ref().and_then(|r| r.try_get("", name).ok()).unwrap_or(0) };
    if get("org") >= DAILY_PER_ORGANIZATION {
        return Ok(Err(format!(
            "this organization has sent {DAILY_PER_ORGANIZATION} invitations in the last 24 hours, the limit; try \
             again tomorrow"
        )));
    }
    if address.is_some() && get("recipient") >= DAILY_PER_RECIPIENT {
        return Ok(Err("that person has been invited too often in the last 24 hours; try again tomorrow".into()));
    }
    Ok(Ok(()))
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

    /// The pending invitations for `user`: recorded for them (`for_user_id`), or to their verified email, or to one of
    /// their logins on github.com or gitlab.com (a self-managed instance's logins are its own). Newest first.
    ///
    /// # Errors
    /// On a database error.
    pub async fn pending_for(
        db: &impl ConnectionTrait,
        user: &super::_entities::users::Model,
        logins: &[super::_entities::identities::Model],
    ) -> ModelResult<Vec<Self>> {
        let email = user.email_verified_at.is_some().then(|| user.email.to_lowercase());
        let all = Entity::find()
            .filter(invitations::Column::AcceptedAt.is_null())
            .order_by_desc(invitations::Column::Id)
            .all(db)
            .await?;
        Ok(all
            .into_iter()
            .filter(|i| {
                i.for_user_id == Some(user.id)
                    || i.email.as_deref().is_some_and(|e| Some(e.to_lowercase()) == email)
                    || i.login.as_deref().is_some_and(|l| {
                        logins.iter().any(|id| {
                            id.site.is_empty()
                                && Some(id.forge.as_str()) == i.forge.as_deref()
                                && id.login.eq_ignore_ascii_case(l)
                        })
                    })
            })
            .collect())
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
