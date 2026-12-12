//! What gitlab.com says about a project (sc-12722): whether it's public, and whether its licence is OSI-approved, as
//! GitHub's check does ([`super::check`]). Only projects VisualCI reaches through its bot on gitlab.com are asked
//! (`project`): the open source pool covers github.com and gitlab.com, never a self-managed GitLab (sc-8738).
//!
//! GitLab names a licence it recognises (`license.key`, licensee's lowercase ids such as `mit` or `gpl-3.0`); one it
//! can't name (`other`) or doesn't find is read from its file, as GitHub's `NOASSERTION` is ([`LicenceFile::read_with`]).

use serde_json::Value;

use super::{LicenceFile, Project, Read, Status, osi};
use crate::config::Gitlab;
use crate::forge::gitlab;

/// Ask gitlab.com about a project's repository. `None` when GitLab couldn't answer or the bot isn't configured: the
/// project keeps what it had.
pub(super) async fn check(p: &Project) -> Option<Status> {
    let Some(url) = p.repository_url.as_deref() else {
        return Some(Status::no(false, "It isn't linked to a repository."));
    };
    let config = laravel::config().get::<Gitlab>().cloned()?;
    let token = config.bot_token.filter(|t| !t.is_empty())?;
    let base = config.url.trim_end_matches('/').to_string();
    let reference = p.repository_id.clone().or_else(|| crate::forge::Repository::parse_gitlab(url).map(|r| r.path))?;
    let answer = async {
        let Some(project) = gitlab::project_with_licence(&base, &token, &reference).await? else { return Ok(None) };
        let file = match named(&project) {
            Some(_) => None,
            None if public(&project) => licence_file(&base, &token, &reference, &project).await?,
            None => None,
        };
        Ok::<_, laravel::Error>(Some((project, file)))
    };
    match answer.await {
        Ok(Some((project, file))) => {
            let name = project["path"].as_str().map(str::to_string);
            // Matching a text against every licence takes a moment: off the async threads
            let read = tokio::task::spawn_blocking(move || match file {
                Some(file) => file.read_with(&[], name.as_deref(), None).map(Some),
                None => Some(None),
            })
            .await;
            match read {
                Ok(Some(read)) => Some(status(&project, read.as_ref())),
                Ok(None) => None,
                Err(e) => {
                    tracing::error!(project_id = p.id, error = %e, "couldn't read a GitLab project's licence");
                    None
                }
            }
        }
        Ok(None) => Some(Status::no(false, "VisualCI can't see its repository.")),
        Err(e) => {
            tracing::warn!(project_id = p.id, error = %e, "couldn't check a GitLab project's repository");
            None
        }
    }
}

/// What GitLab's answer about a project (`GET /projects/:id?license=true`) means, with its licence file when GitLab
/// couldn't name the licence.
#[must_use]
pub fn status(project: &Value, file: Option<&Read>) -> Status {
    if !public(project) {
        return Status::no(false, "Its repository is private.");
    }
    match named(project) {
        Some(l) if osi(l) => Status { repository_public: true, open_source: true, note: format!("Public, {l}.") },
        Some(l) => Status::no(true, format!("Its licence ({l}) isn't OSI-approved.")),
        None => {
            let said = if project["license"]["key"].is_string() {
                "GitLab can't tell which licence its repository has"
            } else {
                "GitLab finds no licence in its repository"
            };
            Status::from_file(said, file)
        }
    }
}

/// Public to everyone: an `internal` project is visible only to the instance's users, so it counts as private.
fn public(project: &Value) -> bool {
    project["visibility"] == "public"
}

/// The SPDX id of the licence GitLab names (its key, matched without case: `gpl-3.0` is `GPL-3.0`), or `None` when it
/// names none or one SPDX doesn't list (`other`).
fn named(project: &Value) -> Option<&'static str> {
    let key = project["license"]["key"].as_str()?;
    spdx::identifiers::LICENSES.iter().map(|l| l.name).find(|name| name.eq_ignore_ascii_case(key))
}

/// The licence file GitLab found (`license_url`, a blob URL on the default branch), or else the first file at the
/// repository's root named like a licence.
async fn licence_file(
    base: &str,
    token: &str,
    reference: &str,
    project: &Value,
) -> laravel::Result<Option<LicenceFile>> {
    let Some(branch) = project["default_branch"].as_str() else { return Ok(None) };
    let prefix = project["web_url"].as_str().map(|w| format!("{w}/-/blob/{branch}/"));
    let found = project["license_url"].as_str().zip(prefix).and_then(|(u, p)| u.strip_prefix(&p).map(str::to_string));
    let path = match found {
        Some(path) => Some(path),
        None => gitlab::root_files(base, token, reference, branch)
            .await?
            .into_iter()
            .find(|n| super::super::gnu_notice::may_be_licence(n)),
    };
    let Some(path) = path else { return Ok(None) };
    let text = gitlab::file_text(base, token, reference, branch, &path).await?;
    Ok(text.map(|text| LicenceFile { path, text }))
}
