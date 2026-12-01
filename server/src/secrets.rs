//! Secrets derived from the server's own key (`settings.secrets_key`, `VISUALCI_SECRETS_KEY`): values VisualCI must
//! check later without storing them, like each project's GitLab webhook secret.

use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::settings::Settings;

/// The secret a project's GitLab webhook sends as `X-Gitlab-Token`: HMAC-SHA256 of the project's ID under the server's
/// key, so each project has its own and nothing is stored. `None` without a key.
#[must_use]
pub fn webhook_secret(settings: &Settings, project_pid: &uuid::Uuid) -> Option<String> {
    let key = settings.secrets_key.as_deref().filter(|k| !k.trim().is_empty())?;
    let mut mac = Hmac::<Sha256>::new_from_slice(key.trim().as_bytes()).ok()?;
    mac.update(format!("gitlab-webhook:{project_pid}").as_bytes());
    Some(format!("vciwh_{}", hex::encode(mac.finalize().into_bytes())))
}

/// The AES-256-GCM key for secrets stored in the database (self-managed GitLab instances' OAuth secrets and project
/// access tokens): SHA-256 of the server's key under its own label, so it differs from the webhook secrets' HMAC key.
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
pub fn encrypt(settings: &Settings, plaintext: &str) -> Option<String> {
    encrypt_with(settings.secrets_key.as_deref(), plaintext)
}

fn encrypt_with(key: Option<&str>, plaintext: &str) -> Option<String> {
    use aes_gcm::aead::{Aead, AeadCore, OsRng};
    use base64::Engine;
    let cipher = cipher(key)?;
    let nonce = aes_gcm::Aes256Gcm::generate_nonce(&mut OsRng);
    let mut out = nonce.to_vec();
    out.extend(cipher.encrypt(&nonce, plaintext.as_bytes()).ok()?);
    Some(format!("v1:{}", base64::engine::general_purpose::STANDARD.encode(out)))
}

/// Decrypt what [`encrypt`] stored. `None` when the key is missing or different, or the value was tampered with.
#[must_use]
pub fn decrypt(settings: &Settings, stored: &str) -> Option<String> {
    decrypt_with(settings.secrets_key.as_deref(), stored)
}

fn decrypt_with(key: Option<&str>, stored: &str) -> Option<String> {
    use aes_gcm::aead::Aead;
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(stored.strip_prefix("v1:")?).ok()?;
    if bytes.len() < 12 {
        return None;
    }
    let (nonce, ciphertext) = bytes.split_at(12);
    let plain = cipher(key)?.decrypt(aes_gcm::Nonce::from_slice(nonce), ciphertext).ok()?;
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
}
