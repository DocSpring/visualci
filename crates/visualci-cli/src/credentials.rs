//! Where `visualci login` keeps the personal access token it gets: the macOS Keychain on a Mac, else a file only its
//! owner can read (`$XDG_CONFIG_HOME/visualci/credentials.json`, or `~/.config`, mode 0600; on Windows without HOME,
//! `%APPDATA%\visualci`, which Windows keeps private to the user), keyed by API URL so a dev server and production keep
//! their own. `VISUALCI_TOKEN` and `--token` always win over a stored token.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};

#[cfg(target_os = "macos")]
const SERVICE: &str = "visualci";

fn file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        // Windows has no HOME outside Git Bash: its per-user settings folder
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join("visualci").join("credentials.json"))
}

fn read_file() -> BTreeMap<String, String> {
    file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write_file(map: &BTreeMap<String, String>) -> Result<PathBuf> {
    let path = file().context("no home directory to keep the token in; set VISUALCI_TOKEN instead")?;
    std::fs::create_dir_all(path.parent().expect("a file has a folder"))?;
    let text = serde_json::to_string_pretty(map)?;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&path)?;
        // An existing file keeps its mode; make sure it's the owner's alone.
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        f.write_all(text.as_bytes())?;
    }
    #[cfg(not(unix))]
    std::fs::write(&path, text)?;
    Ok(path)
}

/// The stored token for an API, if there is one.
pub fn load(api_url: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Ok(token) = keyring::Entry::new(SERVICE, api_url).and_then(|e| e.get_password()) {
        return Some(token);
    }
    read_file().get(api_url).cloned()
}

/// Keep a token for an API. Returns where it went, to tell the person.
///
/// # Errors
/// When neither the keychain nor the file can be written.
pub fn save(api_url: &str, token: &str) -> Result<String> {
    #[cfg(target_os = "macos")]
    if keyring::Entry::new(SERVICE, api_url).and_then(|e| e.set_password(token)).is_ok() {
        return Ok("the macOS Keychain".to_string());
    }
    let mut map = read_file();
    map.insert(api_url.to_string(), token.to_string());
    Ok(write_file(&map)?.display().to_string())
}

/// Forget the token for an API. Returns whether there was one.
///
/// # Errors
/// When the file can't be written.
pub fn delete(api_url: &str) -> Result<bool> {
    let mut found = false;
    #[cfg(target_os = "macos")]
    if keyring::Entry::new(SERVICE, api_url).and_then(|e| e.delete_credential()).is_ok() {
        found = true;
    }
    let mut map = read_file();
    if map.remove(api_url).is_some() {
        write_file(&map)?;
        found = true;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(unix)]
    fn a_token_is_kept_per_api_in_a_file_only_its_owner_reads() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("visualci-cred-{}", std::process::id()));
        // SAFETY: this test is the only one in the binary touching XDG_CONFIG_HOME.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir) };
        if cfg!(target_os = "macos") {
            return; // The Keychain is used there.
        }
        super::save("https://api.example", "vcu_one").unwrap();
        super::save("http://localhost:5150", "vcu_two").unwrap();
        assert_eq!(super::load("https://api.example").as_deref(), Some("vcu_one"));
        assert_eq!(super::load("http://localhost:5150").as_deref(), Some("vcu_two"));
        let mode = std::fs::metadata(dir.join("visualci/credentials.json")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(super::delete("https://api.example").unwrap());
        assert!(super::load("https://api.example").is_none());
        assert!(!super::delete("https://api.example").unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }
}
