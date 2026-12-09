//! Page text, stored once by its SHA-256 in `texts` (lz4-compressed). Page rows and render pages hold the hash.

use std::collections::{BTreeMap, HashMap};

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
    let rows: Vec<Row> =
        rows(&shas, bodies).into_iter().map(|(s, b)| Row { sha256: s.to_string(), body: b.to_string() }).collect();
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

/// The rows [`store`] upserts: each text once, in hash order. Every upsert of `texts` takes its rows' locks in the
/// same order, so comparisons storing overlapping texts at once wait for each other rather than deadlock (visualcihq/fop
/// build 8, 9 Dec 2026: 67 PDFs compared at once, their texts upserted in each `HashMap`'s order, failed one with
/// "deadlock detected").
#[must_use]
pub fn rows<'a>(shas: &'a [String], bodies: &[&'a str]) -> Vec<(&'a str, &'a str)> {
    let unique: BTreeMap<&str, &str> = shas.iter().map(String::as_str).zip(bodies.iter().copied()).collect();
    unique.into_iter().collect()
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
