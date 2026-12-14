//! The GitHub App key the tests that fake GitHub sign with, and another key GitHub never published.

fn new_key() -> String {
    use base64::Engine;
    use rsa::{Generate, pkcs1::EncodeRsaPrivateKey};
    let key = rsa::PrivateKey::generate();
    let pem = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("its PEM");
    base64::engine::general_purpose::STANDARD.encode(pem.as_bytes())
}

/// A GitHub App key made once per run (base64 of its PEM).
pub fn app_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(new_key)
}

/// Another key made once per run: a stranger's, which GitHub never published.
pub fn stranger_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(new_key)
}

/// The key id GitHub's faked JWKS publishes [`app_key`] under, and the test ID tokens name.
pub const KID: &str = "test-key";

/// A PEM key's bytes, from the base64 the App setting takes.
pub fn pem(base64_pem: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(base64_pem).expect("base64")
}

/// GitHub's JWKS for its Actions ID tokens, publishing [`app_key`] as [`KID`].
pub fn jwks() -> serde_json::Value {
    use serde_json::json;
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(&pem(app_key())).expect("the key");
    let jwk = jsonwebtoken::jwk::Jwk::from_encoding_key(&key, jsonwebtoken::Algorithm::RS256).expect("its JWK");
    let mut jwk = serde_json::to_value(jwk).expect("JSON");
    jwk["kid"] = json!(KID);
    jwk["use"] = json!("sig");
    json!({ "keys": [jwk] })
}
