use super::*;
use serde_json::json;

fn settings() -> Settings {
    Settings {
        audience: DEFAULT_AUDIENCE.into(),
        jwks_url: String::new(),
        exchanges_per_repository: 1,
        builds_per_run: 1,
    }
}

fn claims(now: i64) -> Value {
    json!({
        "iss": ISSUER, "aud": DEFAULT_AUDIENCE, "exp": now + 300, "iat": now, "nbf": now - 5,
        "repository": "acme/site", "repository_id": "42", "repository_owner_id": "7", "run_id": "99",
        "run_attempt": "1", "event_name": "push", "ref": "refs/heads/main", "sha": "a".repeat(40),
    })
}

#[test]
fn a_github_actions_tokens_claims_are_read() {
    let now = 1_800_000_000;
    let c = check_claims(&settings().audience, &claims(now), now).expect("taken");
    assert_eq!((c.repository_id.as_str(), c.run_id.as_str(), c.git_ref.as_str()), ("42", "99", "refs/heads/main"));
}

#[test]
fn wrong_issuer_audience_or_times_are_refused() {
    let now = 1_800_000_000;
    let cases: [(&str, Value); 8] = [
        ("issuer", json!("https://example.com")),
        ("audience", json!("https://visualci.com")),
        ("expired", json!(now - LEEWAY_SECONDS - 1)),
        ("not yet", json!(now + LEEWAY_SECONDS + 10)),
        ("too old", json!(now - MAX_AGE_SECONDS - 1)),
        ("no run", Value::Null),
        ("id not digits", json!("42abc")),
        ("audience list", json!(["https://other"])),
    ];
    for (what, value) in cases {
        let mut c = claims(now);
        match what {
            "issuer" => c["iss"] = value,
            "audience" | "audience list" => c["aud"] = value,
            "expired" => c["exp"] = value,
            "not yet" => c["nbf"] = value,
            "too old" => c["iat"] = value,
            "no run" => c["run_id"] = value,
            _ => c["repository_id"] = value,
        }
        assert!(check_claims(&settings().audience, &c, now).is_err(), "{what} should be refused");
    }
}

#[test]
fn only_rs256_headers_with_a_key_id_are_read() {
    use base64::Engine;
    let enc = |v: Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
    assert_eq!(header_kid(&enc(json!({ "alg": "RS256", "kid": "k1", "typ": "JWT" }))), Ok("k1".into()));
    for bad in [
        json!({ "alg": "none", "kid": "k1" }),
        json!({ "alg": "HS256", "kid": "k1" }),
        json!({ "alg": "RS512", "kid": "k1" }),
        json!({ "alg": "RS256" }),
        json!({ "alg": "RS256", "kid": "k1", "typ": "jwe" }),
    ] {
        assert!(header_kid(&enc(bad.clone())).is_err(), "{bad}");
    }
}

#[test]
fn a_jwks_keeps_rsa_signing_keys_only() {
    let keys = keys_of(&json!({ "keys": [
        { "kty": "RSA", "kid": "a", "n": "n", "e": "AQAB", "alg": "RS256", "use": "sig" },
        { "kty": "RSA", "kid": "b", "n": "n", "e": "AQAB", "use": "enc" },
        { "kty": "EC", "kid": "c", "x": "x", "y": "y" },
        { "kty": "RSA", "kid": "d", "n": "n", "e": "AQAB", "alg": "RS384" },
    ]}));
    assert_eq!(keys.keys().collect::<Vec<_>>(), ["a"]);
}
