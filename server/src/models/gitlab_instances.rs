//! Self-managed GitLab instances an organization signs in with (`_entities::gitlab_instances`): its admin registers
//! the base URL and an OAuth application made on the instance, whose secret is stored encrypted. People then sign in at
//! `/auth/gitlab-<instance id>`, and the organization's projects there link with an access token.

use loco_rs::prelude::*;

pub use super::_entities::gitlab_instances::{self, ActiveModel, Entity, Model};
use crate::settings::Settings;

/// A self-managed instance's base URL, normalised: `https://gitlab.example.com` (http only for a local development
/// server). `None` for anything else, including gitlab.com (VisualCI's own).
#[must_use]
pub fn normalise_base(input: &str, allow_http: bool) -> Option<String> {
    let s = input.trim().trim_end_matches('/');
    let url = url::Url::parse(s).ok()?;
    let ok_scheme = url.scheme() == "https" || (allow_http && url.scheme() == "http");
    let host = url.host_str()?.to_ascii_lowercase();
    // An IP address never goes through the resolver that keeps requests to public addresses
    // (`forge::outbound`), so only a name is accepted (development's local GitLab aside).
    let ip_literal = !matches!(url.host(), Some(url::Host::Domain(_)));
    if !ok_scheme
        || url.path() != "/" && !url.path().is_empty()
        || url.query().is_some()
        || host.ends_with("gitlab.com")
        || ip_literal && !allow_http
    {
        return None;
    }
    Some(match url.port() {
        Some(p) => format!("{}://{host}:{p}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    })
}

/// The organization's instance at a base URL.
///
/// # Errors
/// On a database error.
pub async fn for_site(db: &impl ConnectionTrait, organization_id: i64, base_url: &str) -> ModelResult<Option<Model>> {
    Ok(Entity::find()
        .filter(gitlab_instances::Column::OrganizationId.eq(organization_id))
        .filter(gitlab_instances::Column::BaseUrl.eq(base_url.trim_end_matches('/').to_ascii_lowercase()))
        .one(db)
        .await?)
}

/// An organization's instances.
///
/// # Errors
/// On a database error.
pub async fn for_organization(db: &impl ConnectionTrait, organization_id: i64) -> ModelResult<Vec<Model>> {
    Ok(Entity::find()
        .filter(gitlab_instances::Column::OrganizationId.eq(organization_id))
        .order_by_asc(gitlab_instances::Column::Id)
        .all(db)
        .await?)
}

/// Every instance (the hourly sync goes through each).
///
/// # Errors
/// On a database error.
pub async fn all(db: &impl ConnectionTrait) -> ModelResult<Vec<Model>> {
    Ok(Entity::find().order_by_asc(gitlab_instances::Column::Id).all(db).await?)
}

/// An instance to register: its URL, and the OAuth application its admin made there.
#[derive(Debug, Clone, serde::Deserialize, schemars::JsonSchema)]
pub struct NewInstance {
    /// `https://gitlab.example.com`.
    pub base_url: String,
    /// The OAuth application's ID and secret.
    pub client_id: String,
    pub client_secret: String,
}

/// Register an instance for an organization, or replace its OAuth application.
///
/// # Errors
/// `Message` for a bad URL, an empty application, or a server without `VISUALCI_SECRETS_KEY`.
pub async fn upsert(
    db: &DatabaseConnection,
    settings: &Settings,
    organization_id: i64,
    new: &NewInstance,
    user_id: i64,
    allow_http: bool,
) -> ModelResult<Model> {
    let (base_url, client_id, client_secret) = (&new.base_url, &new.client_id, &new.client_secret);
    let base = normalise_base(base_url, allow_http).ok_or_else(|| {
        ModelError::Message(
            "the instance's URL is its https:// address with no path, like https://gitlab.example.com".into(),
        )
    })?;
    let (client_id, client_secret) = (client_id.trim(), client_secret.trim());
    if client_id.is_empty() || client_secret.is_empty() {
        return Err(ModelError::Message("the OAuth application's ID and secret are both needed".into()));
    }
    let secret = crate::secrets::encrypt(settings, client_secret)
        .ok_or_else(|| ModelError::Message("this server can't store secrets (no VISUALCI_SECRETS_KEY)".into()))?;
    if let Some(existing) = for_site(db, organization_id, &base).await? {
        let mut a = existing.into_active_model();
        a.client_id = Set(client_id.to_string());
        a.client_secret_enc = Set(secret);
        a.updated_at = Set(chrono::Utc::now().into());
        return Ok(a.update(db).await?);
    }
    Ok(ActiveModel {
        pid: Set(Uuid::new_v4()),
        organization_id: Set(organization_id),
        base_url: Set(base),
        client_id: Set(client_id.to_string()),
        client_secret_enc: Set(secret),
        created_by: Set(Some(user_id)),
        ..Default::default()
    }
    .insert(db)
    .await?)
}

/// The instance's forge, for sign-in.
#[must_use]
pub fn forge(settings: &Settings, instance: &Model) -> Option<crate::forge::Forge> {
    let secret = crate::secrets::decrypt(settings, &instance.client_secret_enc)?;
    Some(crate::forge::Forge::gitlab_instance(instance, secret, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_instance_urls() {
        assert_eq!(normalise_base("https://GitLab.Example.com/", false).as_deref(), Some("https://gitlab.example.com"));
        assert_eq!(
            normalise_base("https://git.example.com:8443", false).as_deref(),
            Some("https://git.example.com:8443")
        );
        assert_eq!(normalise_base("http://git.example.com", false), None, "https only");
        assert_eq!(normalise_base("http://localhost:5196", true).as_deref(), Some("http://localhost:5196"));
        assert_eq!(normalise_base("https://git.example.com/gitlab", false), None, "no relative URL root");
        assert_eq!(normalise_base("https://gitlab.com", false), None, "gitlab.com is VisualCI's own");
        assert_eq!(normalise_base("not a url", false), None);
        for ip in ["https://10.0.0.5", "https://127.0.0.1:8443", "https://[::1]", "https://169.254.169.254"] {
            assert_eq!(normalise_base(ip, false), None, "{ip}: an address, not a name");
        }
    }
}
