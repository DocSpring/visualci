//! The ID tokens, GitHub and settings cigen's pass-record store tests share (`cigen_store`, `cigen_client`): tokens
//! are signed with a key made for the run and published in a faked JWKS, and each test gets repository and owner ids of
//! its own.

use crate::github_key::app_key;
use app::forge::github_oidc::ISSUER;
use laravel::db;
use laravel::http::client::HttpFake;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

pub const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
pub const JWKS_URL: &str = "https://oidc.github.test/.well-known/jwks";
pub const KID: &str = "test-key";

pub fn configured(envs: &[(&'static str, &'static str)]) -> Application {
    let mut all = vec![
        ("VISUALCI_GITHUB_APP_ID", "1"),
        ("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key()),
        ("VISUALCI_GITHUB_OIDC_JWKS_URL", JWKS_URL),
        ("VISUALCI_CIGEN_INSTALLATION", "990"),
    ];
    all.extend_from_slice(envs);
    app::testing::configure().with_envs(all).create()
}

pub fn with_github() -> Application {
    configured(&[])
}

pub fn with_two_passes_each() -> Application {
    configured(&[("VISUALCI_CIGEN_PASSES_PER_OWNER", "2")])
}

pub fn with_few_calls() -> Application {
    configured(&[("VISUALCI_CIGEN_RECORDS_PER_OWNER_HOUR", "2"), ("VISUALCI_CIGEN_LOOKUPS_PER_OWNER_MINUTE", "2")])
}

pub fn with_few_tokenless_lookups() -> Application {
    configured(&[
        ("VISUALCI_CIGEN_TOKENLESS_LOOKUPS_PER_ADDRESS_MINUTE", "2"),
        ("VISUALCI_CIGEN_TOKENLESS_LOOKUPS_PER_REPOSITORY_MINUTE", "3"),
        ("VISUALCI_CIGEN_LOOKUPS_PER_OWNER_MINUTE", "2"),
    ])
}

pub fn without_our_installation() -> Application {
    configured(&[("VISUALCI_CIGEN_INSTALLATION", "")])
}

/// A repository of the test's own: its id, its owner's id and the owner's installation of the App.
#[derive(Clone, Copy)]
pub struct Repo {
    pub id: i64,
    pub owner: i64,
    pub installation: i64,
}

pub fn repo() -> Repo {
    let n = i64::from(u32::from_str_radix(&laravel::str::uuid7().simple().to_string()[24..], 16).unwrap() >> 2);
    Repo { id: 1_000_000 + n, owner: 2_000_000_000 + n, installation: 3_000_000_000 + n }
}

pub fn pem(base64_pem: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(base64_pem).expect("base64")
}

pub fn jwks() -> Value {
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(&pem(app_key())).expect("the key");
    let jwk = jsonwebtoken::jwk::Jwk::from_encoding_key(&key, jsonwebtoken::Algorithm::RS256).expect("its JWK");
    let mut jwk = serde_json::to_value(jwk).expect("JSON");
    jwk["kid"] = json!(KID);
    jwk["use"] = json!("sig");
    json!({ "keys": [jwk] })
}

/// A run's claims on `repo`, for cigen: `event` on `git_ref`.
pub fn claims(repo: Repo, event: &str, git_ref: &str) -> Value {
    let now = laravel::now().timestamp().as_second();
    json!({
        "iss": ISSUER, "aud": "cigen", "iat": now, "nbf": now - 5, "exp": now + 300,
        "jti": laravel::str::uuid7().to_string(), "sub": format!("repo:acme/site:ref:{git_ref}"),
        "repository": "acme/site", "repository_id": repo.id.to_string(), "repository_owner": "acme",
        "repository_owner_id": repo.owner.to_string(), "run_id": "99", "run_number": "5", "run_attempt": "1",
        "event_name": event, "ref": git_ref, "sha": SHA, "actor": "someone", "workflow": "CI",
    })
}

pub fn signed(claims: &Value, key: &str) -> String {
    let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
    header.kid = Some(KID.into());
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(&pem(key)).expect("the key");
    jsonwebtoken::encode(&header, claims, &key).expect("signed")
}

pub fn token(repo: Repo, event: &str, git_ref: &str) -> String {
    signed(&claims(repo, event, git_ref), app_key())
}

pub fn push_main(repo: Repo) -> String {
    token(repo, "push", "refs/heads/main")
}

pub fn pull_request(repo: Repo, number: u32) -> String {
    token(repo, "pull_request", &format!("refs/pull/{number}/merge"))
}

/// GitHub: the JWKS, and `repo` as `installation` sees it (`private`, default branch main), or not at all.
pub fn github_through(repo: Repo, installation: i64, private: bool) -> HttpFake {
    laravel::http::client::fake()
        .with(JWKS_URL, jwks())
        .with(&format!("api.github.com/app/installations/{installation}/access_tokens"), json!({ "token": "t" }))
        .with(
            &format!("api.github.com/repositories/{}", repo.id),
            json!({
                "id": repo.id, "full_name": "acme/site", "owner": { "id": repo.owner, "login": "acme" },
                "default_branch": "main", "private": private, "visibility": if private { "private" } else { "public" },
            }),
        )
        .prevent_stray_requests()
}

/// GitHub through the owner's own installation, which the database lists.
pub async fn installed(repo: Repo, private: bool) -> laravel::Result<HttpFake> {
    let (installation, owner) = (repo.installation.to_string(), repo.owner.to_string());
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type) \
         VALUES ({installation}, {owner}, 'acme', 'Organization')"
    )
    .update()
    .await?;
    Ok(github_through(repo, repo.installation, private))
}

pub fn key(job: &str, n: u8) -> String {
    format!("cigen/1/0/{job}/{}", format!("{n:02x}").repeat(32))
}
