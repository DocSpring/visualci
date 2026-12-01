//! `visualci login`'s device-code sign-in (in the style of RFC 8628). The CLI asks for a code pair: a secret device
//! code it polls with, and a short user code the person types or follows on the app's /device page. Once they approve
//! it, the next poll gets a new personal access token, and that device code is spent. Codes last ten minutes.

use loco_rs::prelude::*;
use rand::Rng;
use sea_orm::{DbBackend, Statement};

use super::user_tokens;

/// How long a code pair can be approved and collected.
pub const LIFETIME_SECONDS: i64 = 600;
/// How often the CLI may ask.
pub const INTERVAL_SECONDS: i64 = 3;

fn hash(code: &str) -> String {
    visualci_core::sha256_hex(code.as_bytes())
}

/// Letters that can't be mistaken for each other or for digits.
const USER_CODE_ALPHABET: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ";

/// A new code pair: (device code, user code such as `KQHT-WMRP`).
///
/// # Errors
/// On a database error.
pub async fn start(db: &DatabaseConnection, client_name: &str) -> ModelResult<(String, String)> {
    let client: String = client_name.chars().filter(|c| !c.is_control()).take(100).collect();
    let client = if client.trim().is_empty() { "visualci CLI".to_string() } else { client };
    for _ in 0..5 {
        let (device, user) = {
            let mut rng = rand::rng();
            let device: String = (0..40).map(|_| format!("{:x}", rng.random_range(0..16u8))).collect();
            let mut user = String::new();
            for i in 0..8 {
                if i == 4 {
                    user.push('-');
                }
                user.push(USER_CODE_ALPHABET[rng.random_range(0..USER_CODE_ALPHABET.len())] as char);
            }
            (device, user)
        };
        let inserted = db
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "INSERT INTO device_logins (device_code_hash, user_code, client_name, expires_at) \
                 VALUES ($1, $2, $3, now() + make_interval(secs => $4)) ON CONFLICT DO NOTHING",
                [hash(&device).into(), user.clone().into(), client.clone().into(), (LIFETIME_SECONDS as f64).into()],
            ))
            .await?
            .rows_affected();
        if inserted == 1 {
            return Ok((device, user));
        }
    }
    Err(ModelError::Message("couldn't make a code; try again".into()))
}

/// A user code as people type it: upper case, with the dash where it belongs.
pub fn normalize_user_code(code: &str) -> String {
    let letters: String = code.chars().filter(char::is_ascii_alphabetic).map(|c| c.to_ascii_uppercase()).collect();
    if letters.len() == 8 { format!("{}-{}", &letters[..4], &letters[4..]) } else { letters }
}

/// What the approval page shows about a user code: the client's name, or None when there's no such pending code.
///
/// # Errors
/// On a database error.
pub async fn pending(db: &DatabaseConnection, user_code: &str) -> ModelResult<Option<String>> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT client_name FROM device_logins WHERE user_code = $1 AND expires_at > now() \
               AND approved_at IS NULL AND denied_at IS NULL",
            [normalize_user_code(user_code).into()],
        ))
        .await?;
    Ok(row.map(|r| r.try_get::<String>("", "client_name")).transpose()?)
}

/// Approve (for `user_id`) or deny a pending user code. Returns false when there's no such pending code.
///
/// # Errors
/// On a database error.
pub async fn decide(db: &DatabaseConnection, user_code: &str, user_id: i64, approve: bool) -> ModelResult<bool> {
    let column = if approve { "approved_at" } else { "denied_at" };
    let done = db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "UPDATE device_logins SET {column} = now(), user_id = $2 WHERE user_code = $1 AND expires_at > now() \
                   AND approved_at IS NULL AND denied_at IS NULL"
            ),
            [normalize_user_code(user_code).into(), user_id.into()],
        ))
        .await?
        .rows_affected();
    Ok(done == 1)
}

/// What a poll finds.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll {
    /// Not approved yet: ask again after the interval.
    Pending,
    /// Approved: a new personal access token, and whose it is.
    Token {
        token: String,
        user_name: String,
    },
    Denied,
    /// Expired, unknown or already collected.
    Expired,
}

/// The CLI's poll with its device code.
///
/// # Errors
/// On a database error.
pub async fn poll(db: &DatabaseConnection, device_code: &str) -> ModelResult<Poll> {
    // Claim an approved, uncollected code in one statement, so two polls never both get a token.
    let claimed = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE device_logins SET consumed_at = now() WHERE device_code_hash = $1 AND approved_at IS NOT NULL \
               AND consumed_at IS NULL AND expires_at > now() RETURNING user_id, client_name",
            [hash(device_code).into()],
        ))
        .await?;
    if let Some(row) = claimed {
        let user_id: i64 = row.try_get("", "user_id")?;
        let client: String = row.try_get("", "client_name")?;
        let (_, token) = user_tokens::Model::generate(db, user_id, &client).await?;
        let kind = crate::notify::Kind::DeviceSignIn { client: client.clone(), at: crate::notify::now_text() };
        crate::notify::security(db, user_id, &kind, None).await.map_err(|e| ModelError::Any(e.into()))?;
        let user = super::users::Entity::find_by_id(user_id).one(db).await?.ok_or(ModelError::EntityNotFound)?;
        return Ok(Poll::Token { token, user_name: user.name });
    }
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT (denied_at IS NOT NULL) AS denied, (expires_at > now() AND consumed_at IS NULL) AS live \
             FROM device_logins WHERE device_code_hash = $1",
            [hash(device_code).into()],
        ))
        .await?;
    Ok(match row {
        Some(r) if r.try_get::<bool>("", "denied")? => Poll::Denied,
        Some(r) if r.try_get::<bool>("", "live")? => Poll::Pending,
        _ => Poll::Expired,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn user_codes_are_read_the_way_people_type_them() {
        assert_eq!(super::normalize_user_code("kqht wmrp"), "KQHT-WMRP");
        assert_eq!(super::normalize_user_code("KQHT-WMRP"), "KQHT-WMRP");
        assert_eq!(super::normalize_user_code("kq"), "KQ");
    }
}
