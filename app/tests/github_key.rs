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
