//! The request's `x-visualci-ci-job` header ([`crate::domain::ci_jobs`]): never refused, since an older CLI, an agent
//! or a malformed value simply has none.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;

use crate::domain::ci_jobs::CiJob;

/// The header's name.
pub const HEADER: &str = "x-visualci-ci-job";

/// The CI job the request comes from, if it said.
pub struct SentBy(pub Option<CiJob>);

impl<S: Send + Sync> FromRequestParts<S> for SentBy {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(parts.headers.get(HEADER).and_then(|v| v.to_str().ok()).and_then(CiJob::parse)))
    }
}
