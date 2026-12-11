//! Tokens for one build's uploads: what a run without a project token gets once VisualCI has made its build. A fork
//! pull request's run gets one after proving its claim (`forge::fork_uploads`, `vcf_`), and a GitHub Actions run gets
//! one for its OIDC ID token (`forge::github_oidc`, `vco_`). Either works on that build's own routes in the CI API
//! while it's receiving, and reads it until it expires ([`may_use`]); nothing else takes one.
//!
//! A token is `<prefix><build>.<until>.<signature>`: the signature is an HMAC-SHA256 with a key derived from the app
//! key, one key per kind, so a token of one kind never passes for the other.

/// How long an upload token works: GitHub's longest job.
pub const TOKEN_HOURS: i64 = 6;

/// Who an upload token was given to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A fork pull request's run that proved its claim (`forge::fork_uploads`).
    Fork,
    /// A GitHub Actions run of the linked repository, by its OIDC ID token (`forge::github_oidc`).
    GithubOidc,
}

impl Kind {
    /// The token's prefix.
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Fork => "vcf_",
            Self::GithubOidc => "vco_",
        }
    }

    /// The kind a bearer token's prefix names, if it's an upload token.
    #[must_use]
    pub fn of(token: &str) -> Option<Self> {
        [Self::Fork, Self::GithubOidc].into_iter().find(|k| token.starts_with(k.prefix()))
    }

    const fn label(self) -> &'static [u8] {
        match self {
            Self::Fork => b"visualci fork pull request upload token v1",
            Self::GithubOidc => b"visualci github actions oidc upload token v1",
        }
    }
}

/// The key a kind's tokens are signed with: derived from the app key, never the app key itself.
fn token_key(kind: Kind) -> laravel::Result<Vec<u8>> {
    use hmac::{Hmac, Mac};
    let app_key = laravel::config().app.key.clone().ok_or_else(|| laravel::Error::msg("APP_KEY isn't set"))?;
    let mut mac =
        Hmac::<sha2::Sha256>::new_from_slice(app_key.as_bytes()).map_err(|e| laravel::Error::msg(e.to_string()))?;
    mac.update(kind.label());
    Ok(mac.finalize().into_bytes().to_vec())
}

fn signature(key: &[u8], payload: &str) -> laravel::Result<hmac::Hmac<sha2::Sha256>> {
    use hmac::Mac;
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).map_err(|e| laravel::Error::msg(e.to_string()))?;
    mac.update(payload.as_bytes());
    Ok(mac)
}

/// A token of `kind` for one build's uploads, for [`TOKEN_HOURS`].
///
/// # Errors
/// When the app has no key.
pub fn issue(kind: Kind, build_id: i64) -> laravel::Result<String> {
    use base64::Engine;
    use hmac::Mac;
    let until = laravel::now().timestamp().as_second() + TOKEN_HOURS * 3600;
    let payload = format!("{build_id}.{until}");
    let tag = signature(&token_key(kind)?, &payload)?.finalize().into_bytes();
    Ok(format!("{}{payload}.{}", kind.prefix(), base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(tag)))
}

/// The build a token of `kind` is for, while it works.
#[must_use]
pub fn build_of(kind: Kind, token: &str) -> Option<i64> {
    use base64::Engine;
    use hmac::Mac;
    let (payload, tag) = token.strip_prefix(kind.prefix())?.rsplit_once('.')?;
    let tag = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(tag).ok()?;
    signature(&token_key(kind).ok()?, payload).ok()?.verify_slice(&tag).ok()?;
    let (build, until) = payload.split_once('.')?;
    let until: i64 = until.parse().ok()?;
    (laravel::now().timestamp().as_second() < until).then(|| build.parse().ok()).flatten()
}

/// Whether an upload token may make this request of its build: reading the build at any time, anything else only
/// while it's receiving (sending snapshots, finalizing, aborting).
///
/// # Errors
/// The refusal's message.
pub fn may_use(build: &crate::models::Build, method: &axum::http::Method) -> Result<(), String> {
    if method == axum::http::Method::GET || build.state == "receiving" {
        return Ok(());
    }
    Err(format!("build #{} is {}: its upload token only reads it now", build.number, build.state))
}
