//! `visualci login`: a token from the browser.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;

use crate::{credentials, http};

/// The device-code sign-in: ask for a code pair, show the link and code, wait for the person to approve it in the
/// browser, then keep the personal access token it gives.
pub(crate) fn login(api: &str, no_browser: bool) -> Result<()> {
    let http = http::client(Duration::from_secs(30))?;
    let host = std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|h| h.trim().to_string()))
        .or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this machine".to_string());
    let start: serde_json::Value = http
        .post(format!("{api}/api/v1/device/code"))
        .json(&json!({ "name": format!("visualci CLI on {host}") }))
        .send()?
        .error_for_status()?
        .json()?;
    let (device, code) = (start["device_code"].as_str().unwrap_or(""), start["user_code"].as_str().unwrap_or(""));
    let link = start["verification_uri_complete"].as_str().unwrap_or("");
    eprintln!("Open {link}\nand check the code there is {code}. Waiting for you to approve it...");
    if !no_browser {
        open_browser(link);
    }
    let interval = Duration::from_secs(start["interval"].as_u64().unwrap_or(3).max(1));
    let deadline = std::time::Instant::now() + Duration::from_secs(start["expires_in"].as_u64().unwrap_or(600));
    while std::time::Instant::now() < deadline {
        std::thread::sleep(interval);
        let got: serde_json::Value = match http
            .post(format!("{api}/api/v1/device/token"))
            .json(&json!({ "device_code": device }))
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
        {
            Ok(r) => r.json()?,
            Err(_) => continue, // A network blip: ask again.
        };
        match got["status"].as_str() {
            Some("approved") => {
                let token = got["token"].as_str().context("the server approved but sent no token")?;
                let place = credentials::save(api, token)?;
                eprintln!("Signed in as {}. The token is kept in {place}.", got["user"].as_str().unwrap_or("you"));
                return Ok(());
            }
            Some("pending") => {}
            Some("denied") => bail!("the sign-in was denied"),
            _ => bail!("the code expired; run visualci login again"),
        }
    }
    bail!("the code expired; run visualci login again")
}

/// Open a link in the person's browser, when there's one to open. Failing is fine: the link is printed.
pub(crate) fn open_browser(link: &str) {
    let opener = if cfg!(target_os = "macos") {
        Some("open")
    } else if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
        Some("xdg-open")
    } else {
        None
    };
    if let Some(opener) = opener {
        let _ = std::process::Command::new(opener)
            .arg(link)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}
