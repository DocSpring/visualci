//! Office documents (sc-12360): a DOCX, XLSX, PPTX, ODT, ODS or ODP file is converted to a PDF with the image's pinned
//! LibreOffice, and the PDF is drawn like any other. The renderer knows one by its bytes
//! ([`visualci_core::office::sniff`]): a render is given the file's bytes, not its name.
//!
//! The file is untrusted, so LibreOffice runs like the PDF engines: with a cleared environment ([`crate::engine`]),
//! under `prlimit`, within [`TIMEOUT`], in a profile of its own under the render's folder that's thrown away with it.
//! That profile turns off macros and never updates a document's links, so a document can't run code or pull a local
//! file into its pages (the renderer also hides its own environment, which holds its token: [`hide_environment`]).
//! It has no network either ([`crate::no_network`]): nothing a document names on a web server is fetched.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};

use crate::permanent;

/// How long one conversion may take. A render has [`crate::RENDER_TIMEOUT`] in all; this leaves most of it for drawing.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// The most address space LibreOffice may reserve, in bytes. It doesn't start under 2 GiB; the pod's memory limit caps
/// what it really uses.
const ADDRESS_SPACE: u64 = 3 << 30;
/// The largest file LibreOffice may write, in bytes: the PDF, and its profile's files.
const FILE_SIZE: u64 = 256 << 20;

/// The profile's settings: macros off, and links (sections, images and fields that name another file) never updated.
const SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
<item oor:path="/org.openoffice.Office.Writer/Content/Update"><prop oor:name="Link" oor:op="fuse"><value>2</value></prop></item>
<item oor:path="/org.openoffice.Office.Calc/Content/Update"><prop oor:name="Link" oor:op="fuse"><value>2</value></prop></item>
</oor:items>
"#;

/// The PDF to draw for `bytes`, with the Office document's fingerprint ([`visualci_core::office::fingerprint`]), or
/// `None` when `bytes` isn't an Office document (a PDF, drawn as it is).
///
/// # Errors
/// Permanent when the file is a ZIP archive but no Office document VisualCI converts, or LibreOffice can't convert it;
/// transient when the conversion took longer than [`TIMEOUT`] or LibreOffice was killed.
pub async fn convert(bytes: &[u8], dir: &Path) -> Result<Option<(Vec<u8>, String)>> {
    if !bytes.starts_with(b"PK\x03\x04") {
        return Ok(None);
    }
    let Some(content_type) = visualci_core::office::sniff(bytes) else {
        return Err(permanent("the file is a ZIP archive, not a DOCX, XLSX, PPTX, ODT, ODS or ODP document"));
    };
    let ext = visualci_core::office::extension(content_type).unwrap_or("docx");
    let work = dir.join("office");
    let profile = work.join("profile");
    tokio::fs::create_dir_all(profile.join("user")).await?;
    tokio::fs::write(profile.join("user/registrymodifications.xcu"), SETTINGS).await?;
    let source = work.join(format!("source.{ext}"));
    tokio::fs::write(&source, bytes).await?;
    let out = work.join("pdf");
    let mut command = crate::engine("prlimit");
    command
        .arg(format!("--as={ADDRESS_SPACE}"))
        .arg(format!("--fsize={FILE_SIZE}"))
        .args(["--", "soffice", "--headless", "--norestore", "--nolockcheck", "--nologo", "--nodefault"])
        .arg(format!("-env:UserInstallation=file://{}", profile.display()))
        .args(["--convert-to", "pdf", "--outdir"])
        .arg(&out)
        .arg(&source)
        .env("HOME", &work)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    crate::no_network::deny(command.as_std_mut());
    let status = command.output();
    let output = match tokio::time::timeout(TIMEOUT, status).await {
        Ok(output) => output.context("running LibreOffice")?,
        Err(_) => return Err(anyhow!("converting the {} took over {} s", ext.to_uppercase(), TIMEOUT.as_secs())),
    };
    let pdf = tokio::fs::read(out.join("source.pdf")).await.ok().filter(|pdf| pdf.starts_with(b"%PDF"));
    match (output.status.code(), pdf) {
        (Some(0), Some(pdf)) => Ok(Some((pdf, visualci_core::office::fingerprint(bytes)))),
        // Killed (for memory, most likely): another attempt may get through
        (None, _) => Err(anyhow!("LibreOffice was stopped converting the {} ({})", ext.to_uppercase(), output.status)),
        _ => {
            let said = String::from_utf8_lossy(&output.stderr);
            let said = said.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("").trim();
            let why = if said.is_empty() { String::new() } else { format!(": {said}") };
            Err(permanent(format!("LibreOffice couldn't convert the {} to a PDF{why}", ext.to_uppercase())))
        }
    }
}

/// Make this process's memory and environment unreadable to the programs it runs (`PR_SET_DUMPABLE`): they run as the
/// same user, and `/proc/<pid>/environ` would otherwise hand them the renderer's token. A program a document drives
/// (LibreOffice, a PDF engine) gets only the environment [`crate::engine`] gives it.
pub fn hide_environment() {
    // SAFETY: prctl(PR_SET_DUMPABLE, 0) changes only this process's dumpable flag; it takes no pointers.
    let done = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
    if done != 0 {
        eprintln!("couldn't make the renderer undumpable: {}", std::io::Error::last_os_error());
    }
}
