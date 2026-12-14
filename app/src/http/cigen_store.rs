//! `POST /cigen/v1/lookup` and `POST /cigen/v1/record` on the API host: cigen's pass-record store
//! (`domain::cigen_store` has the rules). cigen's client sets `pass_store.url` to `https://api.visualci.com/cigen` and
//! adds the paths itself. Every answer is JSON; cigen runs a job whenever an answer isn't a pass, so any failure here
//! only costs a skip.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use laravel::config::Section;
use laravel::rate_limit::Limit;
use serde_json::{Value, json};

use super::api::{ApiError, bearer};
use crate::config::GithubApp;
use crate::domain::cigen_account;
use crate::domain::cigen_store::{self as store, Caller, Recorded, Settings};

/// A lookup without a token, of a repository that isn't public or has no passes here: the same answer for both.
const PUBLIC_ONLY: &str = "without a token, a lookup reads only a public repository's passes";
use crate::forge::cigen_repositories::{self as repositories, Settings as GithubSettings};
use crate::forge::fork_uploads;
use crate::forge::github_oidc;

/// The largest request body: a lookup of 256 keys is about 30 KB.
pub const MAX_BODY: usize = 64 * 1024;

type Answer = Result<(StatusCode, Json<Value>), ApiError>;

/// The routes, for the API host.
pub fn routes(route: &mut laravel::prelude::Router) {
    route.post("/cigen/v1/lookup", lookup);
    route.post("/cigen/v1/record", record);
}

/// The request's bearer token, if it sent an `Authorization` header (a malformed one is refused like a bad token),
/// and its body as JSON.
async fn read(request: axum::extract::Request) -> Result<(Option<String>, Value), ApiError> {
    let (parts, body) = request.into_parts();
    let token = if parts.headers.contains_key(axum::http::header::AUTHORIZATION) {
        Some(bearer(&parts).unwrap_or_default().to_string())
    } else {
        None
    };
    let bytes = axum::body::to_bytes(body, MAX_BODY)
        .await
        .map_err(|_| ApiError::bad_request(format!("the body is at most {} KB", MAX_BODY / 1024)))?;
    let body = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| ApiError::bad_request("the body isn't a JSON object"))?;
    Ok((token, body))
}

/// The caller a token names, with its repository's scope; a refusal when the token isn't a GitHub Actions ID token
/// for `cigen` (401) or its ref isn't a ref (403).
async fn caller(
    app: &GithubApp,
    oidc: &github_oidc::Settings,
    github: &GithubSettings,
    token: &str,
) -> Result<Caller, ApiError> {
    if token.is_empty() {
        return Err(ApiError::unauthorized("send the GitHub Actions ID token, minted for the audience `cigen`"));
    }
    let claims = match github_oidc::verify(oidc, token, store::AUDIENCE).await? {
        Ok(claims) => claims,
        Err(refused) => return Err(ApiError::unauthorized(refused.0)),
    };
    let ids = store::caller(&claims, None, &[]).map_err(ApiError::forbidden)?;
    let repository = repositories::find(app, github, ids.repository_id, Some(ids.owner_id)).await?;
    let default_branch = repository.as_ref().and_then(|r| r.default_branch.as_deref());
    // Branches the owner lists as trusted on the account page; another owner's (the repository moved) don't count
    let patterns = cigen_account::trusted(ids.owner_id, ids.repository_id).await?;
    store::caller(&claims, default_branch, &patterns).map_err(ApiError::forbidden)
}

/// Take one from an owner's count. A count that can't be read lets the request through: limits fail open.
async fn within(key: String, limit: Limit) -> bool {
    use laravel_cache::rate_limit::Bucket;
    match Bucket::new(&key, limit).attempt().await {
        Ok(Ok(_)) => true,
        Ok(Err(_)) => false,
        Err(e) => {
            tracing::warn!(error = %e, key, "cigen store: a count couldn't be read; letting the request through");
            true
        }
    }
}

/// `POST /cigen/v1/lookup`.
pub async fn lookup(
    app: Section<GithubApp>,
    oidc: Section<github_oidc::Settings>,
    settings: Section<Settings>,
    github: Section<GithubSettings>,
    request: axum::extract::Request,
) -> Response {
    lookup_answer(app, oidc, settings, github, request).await.into_response()
}

/// `POST /cigen/v1/record`.
pub async fn record(
    app: Section<GithubApp>,
    oidc: Section<github_oidc::Settings>,
    settings: Section<Settings>,
    github: Section<GithubSettings>,
    request: axum::extract::Request,
) -> Response {
    record_answer(app, oidc, settings, github, request).await.into_response()
}

/// A lookup: `{"keys": [...]}` with a token, or with `repository_id` and no token (a public
/// repository's trusted passes; a private one's answer is no passes). Answers `{"passed": [...]}`.
async fn lookup_answer(
    app: Section<GithubApp>,
    oidc: Section<github_oidc::Settings>,
    settings: Section<Settings>,
    github: Section<GithubSettings>,
    request: axum::extract::Request,
) -> Answer {
    let request = laravel::http::Request::from_http(request);
    let address = fork_uploads::address_key(request.ip());
    let (token, body) = read(request.into_http()).await?;
    let keys = store::lookup_keys(&body).map_err(ApiError::bad_request)?;
    let (repository_id, scopes) = match token {
        Some(token) => {
            let c = caller(&app, &oidc, &github, &token).await?;
            let limit = Limit::per_minute(settings.lookups_per_owner_minute.max(1));
            if !within(format!("cigen:lookups:{}", c.owner_id), limit).await {
                return Err(too_many("this account's runs sent too many lookups this minute"));
            }
            (c.repository_id, vec![c.scope, "trusted".to_string()])
        }
        None => {
            let Some(repository_id) = body["repository_id"].as_i64() else {
                return Err(ApiError::unauthorized("no token, and no `repository_id`"));
            };
            // Counted apart from the owner's own runs: anyone can send these
            let by_address = Limit::per_minute(settings.tokenless_lookups_per_address_minute.max(1));
            let by_repository = Limit::per_minute(settings.tokenless_lookups_per_repository_minute.max(1));
            if !within(format!("cigen:tokenless:address:{address}"), by_address).await
                || !within(format!("cigen:tokenless:repository:{repository_id}"), by_repository).await
            {
                return Err(too_many("too many lookups without a token this minute"));
            }
            // GitHub is asked only about repositories with passes here, so made-up ids cost nothing. A private
            // repository answers as one with no passes does, so nobody learns which repositories use the store: a
            // 401, as cigen's reference store answers, and the client runs every job.
            let refused = || Err(ApiError::unauthorized(PUBLIC_ONLY));
            let Some(owner_id) = store::owner_of(repository_id).await? else { return refused() };
            match repositories::find(&app, &github, repository_id, Some(owner_id)).await? {
                Some(r) if r.public => (repository_id, vec!["trusted".to_string()]),
                _ => return refused(),
            }
        }
    };
    let scopes: Vec<&str> = scopes.iter().map(String::as_str).collect();
    Ok((StatusCode::OK, Json(store::lookup(repository_id, &scopes, &keys).await?)))
}

fn too_many(message: &str) -> ApiError {
    ApiError::too_many_requests(message).retry_after(60)
}

/// A record: one pass, into the caller's own scope. 201 when kept, 200 when the scope had it already;
/// `{"recorded": false}` when the owner is over a limit.
async fn record_answer(
    app: Section<GithubApp>,
    oidc: Section<github_oidc::Settings>,
    settings: Section<Settings>,
    github: Section<GithubSettings>,
    request: axum::extract::Request,
) -> Answer {
    let (token, body) = read(request).await?;
    let Some(token) = token else {
        return Err(ApiError::unauthorized("a record needs the run's GitHub Actions ID token"));
    };
    let caller = caller(&app, &oidc, &github, &token).await?;
    if let Some(reason) = caller.refuse_record {
        return Err(ApiError::forbidden(reason));
    }
    let pass = store::record_body(&body).map_err(ApiError::bad_request)?;
    let limit = Limit::per_hour(settings.records_per_owner_hour.max(1));
    if !within(format!("cigen:records:{}", caller.owner_id), limit).await {
        return Ok((StatusCode::OK, Json(json!({ "recorded": false }))));
    }
    Ok(match store::record(&settings, &caller, &pass).await? {
        Recorded::New => (StatusCode::CREATED, Json(json!({ "recorded": true }))),
        Recorded::Already => (StatusCode::OK, Json(json!({ "recorded": true }))),
        Recorded::NotKept => (StatusCode::OK, Json(json!({ "recorded": false }))),
    })
}
