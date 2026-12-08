//! The OAuth client's name, for "Approved by Claude Code for Ada": `/mcp` and `/mcp/admin` put it in the request's
//! extensions, and reviews, comments and `whoami` read it from there.

/// The OAuth client's display name, when the request came through one.
#[derive(Clone, Debug)]
pub struct ClientName(pub String);

/// Puts the client's name into the request's extensions, when it has one.
pub(crate) async fn name_into(client_id: &str, request: &mut axum::extract::Request) {
    if let Some(name) = name(client_id).await {
        request.extensions_mut().insert(ClientName(name));
    }
}

/// VisualCI's own name for an app it knows, else the name the client registered with. None when it has none or the
/// store can't be read: reviews then name its `client_id`.
async fn name(client_id: &str) -> Option<String> {
    use oauth_provider::Storage as _;
    let oauth = laravel::container::resolve::<oauth_provider_laravel::OAuth>().await.ok()?;
    if let Some(known) = oauth.config().known(client_id) {
        return Some(known.name.clone());
    }
    match oauth.provider().storage().client(client_id).await {
        Ok(client) => client.map(|c| c.name.trim().to_string()).filter(|n| !n.is_empty()),
        Err(e) => {
            tracing::warn!(error = %e, "reading an OAuth client's name");
            None
        }
    }
}
