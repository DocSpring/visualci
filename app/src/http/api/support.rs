//! `POST /api/v1/support/feedback`: the same feedback as MCP's `support_send`, for agents that use the API.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use super::ApiError;
use crate::auth::Principal;
use crate::domain::feedback::{self, FeedbackError};

pub async fn feedback(
    principal: Result<Principal, laravel::Error>,
    headers: axum::http::HeaderMap,
    axum::Json(report): axum::Json<feedback::Report>,
) -> Response {
    let Ok(principal) = principal else {
        let token = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim)
            .unwrap_or_default();
        return ApiError::unauthorized(if token.starts_with("vcu_") {
            "invalid token"
        } else {
            "a personal access token or a project token is required"
        })
        .into_response();
    };
    let (user_id, project_id, account) = match &principal {
        Principal::User { user, .. } => (Some(user.id), None, format!("user:{}", user.id)),
        Principal::Project { project_id, .. } => (None, Some(*project_id), format!("project:{project_id}")),
    };
    let client = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(200).collect());
    let sender = feedback::Sender { user_id, project_id, account, channel: "api", client };
    match feedback::record(sender, report).await {
        Ok((row, duplicate)) => axum::Json(feedback::result(&row, duplicate)).into_response(),
        Err(FeedbackError::Invalid(m)) => ApiError::bad_request(m).into_response(),
        Err(FeedbackError::RateLimited(m)) => {
            (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({ "error": m }))).into_response()
        }
        Err(FeedbackError::Server(e)) => ApiError::server(&e).into_response(),
    }
}
