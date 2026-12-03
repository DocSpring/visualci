//! An MCP client connecting over OAuth in a test, as a real one does: dynamic registration, the consent page,
//! approving it, then the code for tokens. Shared by the tests that need a `vca_` access token.

#![allow(dead_code)]

use std::collections::HashMap;

use app::models::User;
use laravel::testing::prelude::*;
use serde_json::json;

pub const REDIRECT: &str = "http://127.0.0.1:9999/cb";
pub const VERIFIER: &str = "visualci-test-verifier-0123456789-abcdefghijklmnopqrstuvwxyz";
// The S256 challenge of VERIFIER.
pub const CHALLENGE: &str = "v8yzKoHOTGkBq15_ikEfQ4vLdOS_IW3B3JIsz5GmKUc";

pub fn mcp_resource() -> String {
    format!("{}/mcp", laravel::config().app.url.trim_end_matches('/'))
}

pub fn admin_resource() -> String {
    format!("{}/admin", mcp_resource())
}

pub fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish()
}

/// An HTML attribute's value as text.
pub fn unescape(s: &str) -> String {
    [("&#x2f;", "/"), ("&#x2F;", "/"), ("&#x27;", "'"), ("&#39;", "'"), ("&quot;", "\""), ("&lt;", "<"), ("&gt;", ">")]
        .into_iter()
        .fold(s.to_string(), |s, (from, to)| s.replace(from, to))
        .replace("&amp;", "&")
}

/// What connecting got: the access token, or the consent step's status and page when it refused.
pub enum Connected {
    Token(String),
    Refused(u16, String),
}

/// `user` connects a new MCP client for `resource`, asking for `scope`, as an MCP client and its person would: dynamic
/// registration, the consent page, approving it, then the code for tokens.
pub async fn connect(app: &Application, user: &User, resource: &str, scope: &str) -> Connected {
    let registered = app
        .post("/oauth/register")
        .json(json!({ "client_name": "Ops agent", "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "none" }))
        .await;
    registered.assert_status(201);
    let client_id = registered.json()["client_id"].as_str().unwrap().to_string();
    let params = [
        ("response_type", "code"),
        ("client_id", client_id.as_str()),
        ("redirect_uri", REDIRECT),
        ("state", "st"),
        ("code_challenge", CHALLENGE),
        ("code_challenge_method", "S256"),
        ("resource", resource),
        ("scope", scope),
    ];
    let page = app.get(format!("/oauth/authorize?{}", form(&params))).acting_as(user).await;
    if page.status() != 200 {
        return Connected::Refused(page.status().as_u16(), page.text());
    }
    // The consent form's own fields, as the page asks for them (the scope it grants)
    let html = page.text();
    let hidden = regex::Regex::new(r#"<input type="hidden" name="([^"]+)" value="([^"]*)">"#).unwrap();
    let decoded: Vec<(String, String)> =
        hidden.captures_iter(&html).map(|c| (c[1].to_string(), unescape(&c[2]))).collect();
    assert!(decoded.iter().any(|(k, _)| k == "client_id"), "the consent page's form: {html}");
    let mut fields: Vec<(&str, &str)> = decoded.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    fields.push(("decision", "approve"));
    let approved = app
        .post("/oauth/authorize")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin")
        .body(form(&fields))
        .acting_as(user)
        .await;
    if approved.status() != 303 {
        return Connected::Refused(approved.status().as_u16(), approved.text());
    }
    let location = approved.headers()["location"].to_str().unwrap().to_string();
    let back: HashMap<String, String> = url::Url::parse(&location).unwrap().query_pairs().into_owned().collect();
    let token = app
        .post("/oauth/token")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id.as_str()),
            ("code", back["code"].as_str()),
            ("code_verifier", VERIFIER),
            ("redirect_uri", REDIRECT),
            ("resource", resource),
        ]))
        .await;
    let body = token.json().clone();
    Connected::Token(body["access_token"].as_str().unwrap_or_else(|| panic!("an access token: {body}")).to_string())
}

#[track_caller]
pub fn token_of(connected: Connected) -> String {
    match connected {
        Connected::Token(t) => t,
        Connected::Refused(status, page) => {
            let message = page.split("<p>").nth(1).unwrap_or(&page).to_string();
            panic!("refused ({status}): {message}")
        }
    }
}
