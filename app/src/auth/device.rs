//! `visualci login`'s device-code sign-in (in the style of RFC 8628; sc-8900, the auth side, ported from today's
//! server). The CLI asks for a code pair: a secret device code it polls with, and a short user code the person types
//! or follows on the app's /device page. Once they approve it, the next poll gets a new personal token, once, and the
//! person gets a security notice. Codes last ten minutes.

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{User, token_hash};
use crate::notify::outbox::AppUrl;
use crate::notify::{self, Kind, To};

/// The CLI's side, on the `api` group: no session, no CSRF.
pub fn api_routes(route: &mut Router) {
    route.post("/v1/device/code", code);
    route.post("/v1/device/token", token);
}

/// The person's side, on the `web` group.
pub fn routes(route: &mut Router) {
    route.get("/api/ui/device/{code}", show);
    route.post("/api/ui/device/{code}", decide);
}

/// How long a code pair can be approved and collected.
pub const LIFETIME_SECONDS: i64 = 600;
/// How often the CLI may ask.
pub const INTERVAL_SECONDS: i64 = 3;

/// Letters that can't be mistaken for each other or for digits.
const USER_CODE_ALPHABET: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ";

/// A user code such as `KQHT-WMRP`.
fn new_user_code() -> String {
    let mut letters = Vec::new();
    while letters.len() < 8 {
        letters.extend(laravel::str::random(64).bytes().filter(|b| USER_CODE_ALPHABET.contains(b)));
    }
    let code: String = letters[..8].iter().map(|&b| char::from(b)).collect();
    format!("{}-{}", &code[..4], &code[4..])
}

/// A user code as people type it: upper case, with the dash where it belongs.
#[must_use]
pub fn normalize_user_code(code: &str) -> String {
    let letters: String = code.chars().filter(char::is_ascii_alphabetic).map(|c| c.to_ascii_uppercase()).collect();
    if letters.len() == 8 { format!("{}-{}", &letters[..4], &letters[4..]) } else { letters }
}

#[laravel::input]
#[validate(anyone)]
pub struct CodeInput {
    /// What's asking, shown when the person approves: "visualci CLI on ada-laptop".
    name: Option<String>,
}

/// `POST /api/v1/device/code`: a code pair. The person opens `verification_uri_complete` (or `verification_uri` and
/// types `user_code`) and approves; the CLI polls `/api/v1/device/token` with `device_code` every `interval` seconds.
pub async fn code(app: laravel::config::Section<AppUrl>, Valid(p): Valid<CodeInput>) -> laravel::Result<Json<Value>> {
    let client: String = p.name.unwrap_or_default().chars().filter(|c| !c.is_control()).take(100).collect();
    let client = if client.trim().is_empty() { "visualci CLI".to_string() } else { client };
    let lifetime = LIFETIME_SECONDS;
    for _ in 0..5 {
        let device = laravel::str::random(40);
        let user = new_user_code();
        let hash = token_hash(&device);
        let inserted: Option<i64> = db::query!(
            "INSERT INTO device_logins (device_code_hash, user_code, client_name, expires_at) \
             VALUES ({hash}, {user}, {client}, now() + make_interval(secs => {lifetime}::int)) \
             ON CONFLICT DO NOTHING RETURNING id"
        )
        .scalar()
        .await?;
        if inserted.is_some() {
            let uri = format!("{}/device", app.url.trim_end_matches('/'));
            return Ok(Json(json!({
                "device_code": device,
                "user_code": user,
                "verification_uri": uri,
                "verification_uri_complete": format!("{uri}?code={user}"),
                "expires_in": LIFETIME_SECONDS,
                "interval": INTERVAL_SECONDS,
            })));
        }
    }
    Err(laravel::abort_with(503, "couldn't make a code; try again"))
}

#[laravel::input]
#[validate(anyone)]
pub struct TokenInput {
    #[validate(required, max_length(200))]
    device_code: String,
}

/// `POST /api/v1/device/token`, polled: `status` is `pending` (ask again), `denied`, `expired`, or `approved` with a
/// new personal token (`token`), given once.
pub async fn token(Valid(p): Valid<TokenInput>) -> laravel::Result<Json<Value>> {
    let hash = token_hash(&p.device_code);
    // Claim an approved, uncollected code in one statement, so two polls never both get a token.
    let claimed = db::query!(
        "UPDATE device_logins SET consumed_at = now() WHERE device_code_hash = {hash} AND approved_at IS NOT NULL \
           AND consumed_at IS NULL AND expires_at > now() RETURNING user_id, client_name"
    )
    .select_one()
    .await?;
    if let Some(row) = claimed {
        let user_id: i64 = row.try_get("user_id")?;
        let client: String = row.try_get("client_name")?;
        let (token, _) = super::tokens::make_user_token(user_id, &client).await?;
        let at = laravel::now().timestamp().strftime("%-d %B %Y, %H:%M UTC").to_string();
        let kind = Kind::DeviceSignIn { client, at };
        let key = format!("device_sign_in:{user_id}:{}", laravel::now().timestamp().as_millisecond());
        notify::queue(&kind, To::User(user_id), None, &key).await?;
        let name: Option<String> = db::query!("SELECT name FROM users WHERE id = {user_id}").scalar().await?;
        return Ok(Json(json!({ "status": "approved", "token": token, "user": name })));
    }
    let row = db::query!(
        "SELECT (denied_at IS NOT NULL) AS denied, (expires_at > now() AND consumed_at IS NULL) AS live \
         FROM device_logins WHERE device_code_hash = {hash}"
    )
    .select_one()
    .await?;
    let status = match row {
        Some(r) if r.try_get::<bool>("denied")? => "denied",
        Some(r) if r.try_get::<bool>("live")? => "pending",
        _ => "expired",
    };
    Ok(Json(json!({ "status": status })))
}

/// `GET /api/ui/device/{code}`: what's asking to sign in with this user code; 404 when there's no such pending code.
pub async fn show(
    Authenticated(_user): Authenticated<User>,
    Params(code): Params<String>,
) -> laravel::Result<Json<Value>> {
    let code = normalize_user_code(&code);
    let client: Option<String> = db::query!(
        "SELECT client_name FROM device_logins WHERE user_code = {code} AND expires_at > now() \
           AND approved_at IS NULL AND denied_at IS NULL"
    )
    .scalar()
    .await?;
    let client = client.ok_or_else(|| laravel::abort(404))?;
    Ok(Json(json!({ "client": client })))
}

#[laravel::input]
#[validate(authenticated)]
pub struct DecideInput {
    approve: bool,
}

/// `POST /api/ui/device/{code}`: approve or deny. Approving gives the waiting CLI a personal token for this person.
pub async fn decide(
    Authenticated(user): Authenticated<User>,
    Params(code): Params<String>,
    Valid(p): Valid<DecideInput>,
) -> laravel::Result<Json<Value>> {
    let (code, user_id) = (normalize_user_code(&code), user.id);
    let decided: Option<i64> = if p.approve {
        db::query!(
            "UPDATE device_logins SET approved_at = now(), user_id = {user_id} WHERE user_code = {code} \
               AND expires_at > now() AND approved_at IS NULL AND denied_at IS NULL RETURNING id"
        )
        .scalar()
        .await?
    } else {
        db::query!(
            "UPDATE device_logins SET denied_at = now(), user_id = {user_id} WHERE user_code = {code} \
               AND expires_at > now() AND approved_at IS NULL AND denied_at IS NULL RETURNING id"
        )
        .scalar()
        .await?
    };
    decided.ok_or_else(|| laravel::abort(404))?;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_codes_read_as_typed() {
        assert_eq!(normalize_user_code("kqht wmrp"), "KQHT-WMRP");
        assert_eq!(normalize_user_code("KQHT-WMRP"), "KQHT-WMRP");
        let code = new_user_code();
        assert_eq!(code.len(), 9);
        assert!(code.chars().all(|c| c == '-' || USER_CODE_ALPHABET.contains(&(c as u8))));
    }
}
