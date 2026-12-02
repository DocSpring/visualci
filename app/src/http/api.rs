//! The REST API, under `/api` (`/api/v1/...`).

use laravel::prelude::*;
use serde_json::json;

pub fn routes(route: &mut Router) {
    route.get("/v1/version", async || {
        Json(json!({ "visualci": env!("CARGO_PKG_VERSION"), "laravel": laravel::VERSION }))
    });
    route.get("/v1/whoami", crate::auth::whoami);
    crate::auth::device::api_routes(route);
    route.fallback(async || laravel::abort(404));
}
