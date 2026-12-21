//! The review reminder email ([`super::Kind::ReviewWaiting`]): one build, or every build that waits for the person in
//! the organization, newest first.

use super::{About, n};

/// A paragraph that starts with this opens with a link, `link:[label](url) and the rest`: the label links to the URL in
/// the HTML, and the text gives the URL after the paragraph. The label comes first, so nothing after it (a branch name)
/// is read as a link.
pub(super) const LINK: &str = "link:";

/// A [`LINK`] paragraph's label, URL and the rest, when the URL is one of the app's own (`app`, the app's URL): a
/// paragraph that starts with words someone wrote (a note, a branch name) could spell a link to anywhere, a
/// `javascript:` one included, so any other URL leaves the paragraph plain text. `None` for any other paragraph.
pub(super) fn linked<'a>(p: &'a str, app: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let rest = p.strip_prefix(LINK)?.strip_prefix('[')?;
    let (label, rest) = rest.split_once("](")?;
    let (url, rest) = rest.split_once(')')?;
    let own = url.strip_prefix(app.trim_end_matches('/')).is_some_and(|path| path.is_empty() || path.starts_with('/'));
    own.then_some((label, url, rest))
}

/// One build a review reminder names: the newest is the email's own fields, the rest its `more`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WaitingBuild {
    pub project: String,
    pub build_number: i32,
    pub branch: String,
    pub pr_number: Option<i32>,
    pub changes: i64,
    pub since: String,
}

/// The subject, paragraphs and button of the email naming `newest` and then `more`.
pub(super) fn render(
    newest: &WaitingBuild,
    more: &[WaitingBuild],
    about: &About<'_>,
) -> (String, Vec<String>, (String, String)) {
    let (slug, org) = (about.org_slug, about.org_name);
    let what = |changes: i64| match changes {
        1 => "1 change".to_string(),
        count => format!("{} changes", n(count)),
    };
    let footer = |projects: &str| {
        format!(
            "You get this because you can approve in {projects}. It comes at most once a day, naming every build that \
             waits for you in {org}. Turn these emails off on your account page, or an admin can turn reminders off \
             in a project's settings."
        )
    };
    let WaitingBuild { project, build_number, branch, pr_number, changes, since } = newest;
    let url = format!("{}/{slug}/{project}/builds/{build_number}", about.app_url);
    if more.is_empty() {
        let path = format!("{slug}/{project}");
        let place = match pr_number {
            Some(pr) => format!("pull request #{pr} ({branch})"),
            None => format!("the {branch} branch"),
        };
        let wait = if *changes == 1 { "waits" } else { "wait" };
        return (
            match pr_number {
                Some(pr) => format!("{} {wait} for your review in {path}, pull request #{pr}", what(*changes)),
                None => format!("{} {wait} for your review in {path}, {branch}", what(*changes)),
            },
            vec![
                format!(
                    "Build #{build_number} of {path}, for {place}, finished on {since}, and nobody has approved or \
                     rejected its changes yet."
                ),
                footer(&path),
            ],
            ("Review the build".into(), url),
        );
    }
    let line = |b: &WaitingBuild| {
        let place = match b.pr_number {
            Some(pr) => format!("pull request #{pr} ({})", b.branch),
            None => b.branch.clone(),
        };
        let url = format!("{}/{slug}/{}/builds/{}", about.app_url, b.project, b.build_number);
        format!(
            "{LINK}[Build #{}]({url}) of {slug}/{}, {place}: {}, finished on {}.",
            b.build_number,
            b.project,
            what(b.changes),
            b.since
        )
    };
    let mut paragraphs = vec![
        "Nobody has approved or rejected these builds' changes yet. The newest build of each pull request or branch \
         is listed, newest first:"
            .to_string(),
    ];
    paragraphs.extend(std::iter::once(newest).chain(more).map(line));
    let one_project = more.iter().all(|b| b.project == *project);
    paragraphs.push(footer(&if one_project { format!("{slug}/{project}") } else { org.to_string() }));
    (
        format!("{} builds wait for your review in {slug}", more.len() + 1),
        paragraphs,
        ("Review the newest build".into(), url),
    )
}
