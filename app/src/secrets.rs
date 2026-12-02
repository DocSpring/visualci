//! Secrets derived from the server's own key (`VISUALCI_SECRETS_KEY`, which lives only in 1Password), ported from
//! today's server: each project's GitLab webhook secret, checked later without being stored, and the secrets VisualCI
//! must keep (self-managed GitLab instances' OAuth secrets and projects' access tokens), stored encrypted.

use hmac::{Hmac, Mac};
use sha2::Sha256;

/// The server's key.
#[derive(Clone, laravel::config::Section)]
pub struct SecretsKey {
    #[env("VISUALCI_SECRETS_KEY")]
    pub key: Option<String>,
}

fn key() -> Option<String> {
    laravel::config().get::<SecretsKey>()?.key.clone().filter(|k| !k.trim().is_empty())
}

/// The secret a project's GitLab webhook sends as `X-Gitlab-Token`: HMAC-SHA256 of the project's ID under the server's
/// key, so each project has its own and nothing is stored. `None` without a key.
#[must_use]
pub fn webhook_secret(project_pid: &laravel::str::Uuid) -> Option<String> {
    webhook_secret_with(key().as_deref(), project_pid)
}

fn webhook_secret_with(key: Option<&str>, project_pid: &laravel::str::Uuid) -> Option<String> {
    let key = key.map(str::trim).filter(|k| !k.is_empty())?;
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).ok()?;
    mac.update(format!("gitlab-webhook:{project_pid}").as_bytes());
    Some(format!("vciwh_{}", hex::encode(mac.finalize().into_bytes())))
}

/// The AES-256-GCM key for stored secrets: SHA-256 of the server's key under its own label, so it differs from the
/// webhook secrets' HMAC key.
fn cipher(key: Option<&str>) -> Option<aes_gcm::Aes256Gcm> {
    use aes_gcm::KeyInit;
    use sha2::Digest;
    let key = key.map(str::trim).filter(|k| !k.is_empty())?;
    let digest = Sha256::digest(format!("visualci-stored-secrets-v1:{key}").as_bytes());
    aes_gcm::Aes256Gcm::new_from_slice(&digest).ok()
}

/// Encrypt a secret for the database: `v1:` and base64 of a random 96-bit nonce followed by the ciphertext. `None`
/// without a key, so nothing is ever stored in the clear.
#[must_use]
pub fn encrypt(plaintext: &str) -> Option<String> {
    encrypt_with(key().as_deref(), plaintext)
}

fn encrypt_with(key: Option<&str>, plaintext: &str) -> Option<String> {
    use aes_gcm::aead::{Aead, Generate, Nonce};
    use base64::Engine;
    let cipher = cipher(key)?;
    let nonce = Nonce::<aes_gcm::Aes256Gcm>::generate();
    let mut out = nonce.to_vec();
    out.extend(cipher.encrypt(&nonce, plaintext.as_bytes()).ok()?);
    Some(format!("v1:{}", base64::engine::general_purpose::STANDARD.encode(out)))
}

/// Decrypt what [`encrypt`] stored. `None` when the key is missing or different, or the value was tampered with.
#[must_use]
pub fn decrypt(stored: &str) -> Option<String> {
    decrypt_with(key().as_deref(), stored)
}

fn decrypt_with(key: Option<&str>, stored: &str) -> Option<String> {
    use aes_gcm::aead::{Aead, Nonce};
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(stored.strip_prefix("v1:")?).ok()?;
    if bytes.len() < 12 {
        return None;
    }
    let (nonce, ciphertext) = bytes.split_at(12);
    let plain = cipher(key)?.decrypt(&Nonce::<aes_gcm::Aes256Gcm>::try_from(nonce).ok()?, ciphertext).ok()?;
    String::from_utf8(plain).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypts_and_decrypts_with_the_same_key_only() {
        let stored = encrypt_with(Some("key-one"), "glpat-secret").unwrap();
        assert!(stored.starts_with("v1:") && !stored.contains("glpat"), "{stored}");
        assert_ne!(stored, encrypt_with(Some("key-one"), "glpat-secret").unwrap(), "a fresh nonce each time");
        assert_eq!(decrypt_with(Some("key-one"), &stored).as_deref(), Some("glpat-secret"));
        assert_eq!(decrypt_with(Some("key-two"), &stored), None, "another key can't read it");
        let mut tampered = stored.clone();
        tampered.pop();
        tampered.push(if stored.ends_with('A') { 'B' } else { 'A' });
        assert_eq!(decrypt_with(Some("key-one"), &tampered), None, "tampering is caught");
        assert_eq!(encrypt_with(None, "x"), None, "never stored in the clear");
        assert_eq!(encrypt_with(Some("  "), "x"), None);
    }

    #[test]
    fn each_project_has_its_own_webhook_secret() {
        let (a, b) = (laravel::str::Uuid::from_u128(1), laravel::str::Uuid::from_u128(2));
        let secret = webhook_secret_with(Some("key"), &a).unwrap();
        assert!(secret.starts_with("vciwh_") && secret.len() == 6 + 64, "{secret}");
        assert_eq!(webhook_secret_with(Some("key"), &a), Some(secret.clone()), "the same each time");
        assert_ne!(webhook_secret_with(Some("key"), &b), Some(secret), "another project's differs");
        assert_eq!(webhook_secret_with(None, &a), None);
    }
}
