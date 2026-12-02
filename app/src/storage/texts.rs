//! Page text, stored once by its SHA-256 in `texts` (lz4-compressed). Page rows and render pages hold the hash.

use std::collections::HashMap;

use laravel::db;

use crate::models::Text;

/// The hash a text is stored under.
#[must_use]
pub fn sha(body: &str) -> String {
    visualci_core::sha256_hex(body.as_bytes())
}

struct Row {
    sha256: String,
    body: String,
}

/// Store texts, once each, and return their hashes in order.
///
/// # Errors
/// On a database error.
pub async fn store(bodies: &[&str]) -> laravel::Result<Vec<String>> {
    let shas: Vec<String> = bodies.iter().map(|b| sha(b)).collect();
    let mut unique: HashMap<&str, &str> = HashMap::new();
    for (s, b) in shas.iter().zip(bodies) {
        unique.insert(s.as_str(), b);
    }
    let rows: Vec<Row> = unique.into_iter().map(|(s, b)| Row { sha256: s.to_string(), body: b.to_string() }).collect();
    // Two parameters a row, well under PostgreSQL's 65,535.
    for chunk in rows.chunks(10_000) {
        // A text stored again that's older than a day gets a new `created_at`: retention deletes only texts older than
        // a day that nothing names, and the page or render naming it now may not be in its keep sets.
        db::query!(
            "INSERT INTO texts (sha256, body) VALUES {...chunk(sha256, body)} \
             ON CONFLICT (sha256) DO UPDATE SET created_at = now() \
             WHERE texts.created_at < now() - interval '12 hours'"
        )
        .insert()
        .await?;
    }
    Ok(shas)
}

/// The texts stored under these hashes.
///
/// # Errors
/// On a database error.
pub async fn load(shas: &[String]) -> laravel::Result<HashMap<String, String>> {
    let mut wanted: Vec<&str> = shas.iter().filter(|s| !s.is_empty()).map(String::as_str).collect();
    wanted.sort_unstable();
    wanted.dedup();
    let mut out = HashMap::new();
    for chunk in wanted.chunks(10_000) {
        for t in Text::query().filter(Text::sha256.is_in(chunk.to_vec())).get().await? {
            out.insert(t.sha256, t.body);
        }
    }
    Ok(out)
}
