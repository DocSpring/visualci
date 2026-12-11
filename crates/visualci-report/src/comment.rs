//! VisualCI's comment on a pull request: its Markdown, from each suite's newest build. The hosted service posts it
//! for its builds (`app::forge::pr_comment`), and Local VisualCI's GitHub Action posts the same comment from a test
//! run's results. Images are links the caller made: signed URLs on the service, files on a branch for the Action.

use serde::{Deserialize, Serialize};
use sha2::Digest;
use visualci_core::thousands;

use crate::md::{code, link, long_text, text};

/// The comment's first line, so a person (or an agent) sees whose it is.
pub const MARKER: &str = "<!-- visualci:pr-comment -->";
/// At most this many changed snapshots get images; the rest are counted, with a link to the build.
pub const MAX_IMAGES: usize = 4;
/// What an unstable snapshot is, under the table when one is shown.
pub const UNSTABLE: &str = "Unstable: it came out differently between runs of the same commit, so the change may not \
                            be the code's. Check it before approving.";
/// At most this many removed snapshots are named.
pub const MAX_REMOVED: usize = 20;
/// The longest comment, in bytes: GitHub refuses one over 65,536 characters, which would leave an old comment up.
/// Past it, the last rows give way to "and N more in the build".
pub const MAX_BODY: usize = 60_000;

/// One changed snapshot: its page with the changes boxed, a before and after close-up of the largest change, and
/// links to the full before and after images, when it has them.
#[derive(Debug, Clone, Default)]
pub struct Change {
    pub name: String,
    pub state: String,
    /// `document`, `image` or `text`: a text snapshot has no images to show.
    pub kind: String,
    pub before: Option<String>,
    pub after: Option<String>,
    /// The changed page's diff overlay with each group of changes boxed ([`comment_images`]).
    pub boxed: Option<String>,
    /// The largest change, before and after, enlarged.
    pub closeup: Option<(String, String)>,
    /// Content moved down or up the page: only the band where it starts is boxed, and the row says so.
    pub moved: bool,
    /// The whole image changed: `boxed` is its before and after side by side, and the row says so.
    pub whole: bool,
    /// The page is too tall to show whole: the rows its boxed image shows, first and past the last, of how many it
    /// has. The row says so.
    pub rows: Option<[u32; 3]>,
    /// How many areas of the shown page an ignore rule masked: left out of its diff, and named in the row, since the
    /// images are shown as they are.
    pub masked: usize,
    /// The shown page draws the same pixels with other text (an invisible OCR layer redone): the row says so, since its
    /// images show no change.
    pub text_only: bool,
    /// It came out differently between runs of the same commit (`snapshots.unstable`): the change may not be the code's.
    pub unstable: bool,
}

/// One suite's newest build for the pull request.
#[derive(Debug, Clone, Default)]
pub struct Suite {
    pub project: String,
    pub name: String,
    pub number: i32,
    pub url: String,
    pub state: String,
    pub review_state: String,
    pub stats: Stats,
    pub error: Option<String>,
    pub changes: Vec<Change>,
    pub more_changes: usize,
    /// How many of those not shown are unstable, so the row counting them says so.
    pub more_unstable: usize,
    pub removed: Vec<String>,
    pub more_removed: usize,
    /// It finished with nothing to compare (`changeset::received_nothing`): its base's snapshots aren't "removed".
    pub received_nothing: bool,
    /// "This PR vs base", across all the pull request's builds of the suite.
    pub pr_vs_base: Option<String>,
    /// The latest review: who made it ("Claude Code for Ada") and their note.
    pub review: Option<Shown>,
}

fn status_line(s: &Suite, words: &Words) -> String {
    match (s.state.as_str(), s.review_state.as_str()) {
        ("failed", _) => format!("failed: {}", s.error.as_deref().unwrap_or("see the build")),
        ("receiving" | "processing", _) => "comparing…".to_string(),
        (_, "pending") => words.pending.to_string(),
        (_, "approved" | "rejected") if s.review.is_some() && s.stats.changes() > 0 => {
            s.review.as_ref().map(Shown::line).unwrap_or_default()
        }
        (_, "approved" | "auto_approved") if s.stats.changes() > 0 => "approved".to_string(),
        (_, "rejected") => "rejected".to_string(),
        (_, "superseded") => "superseded by a newer build".to_string(),
        (_, "closed") => "closed without review".to_string(),
        _ if s.stats.changes() == 0 => "no changes".to_string(),
        _ => s.review_state.replace('_', " "),
    }
}

/// Still receiving or comparing: what looks removed may yet match ("60 removed" ended 60 unchanged, 8 Dec 2026).
fn comparing(s: &Suite) -> bool {
    matches!(s.state.as_str(), "receiving" | "processing")
}

fn counts_of(s: &Suite) -> String {
    let received = s.stats.total.saturating_sub(s.stats.removed);
    match s.state.as_str() {
        _ if comparing(s) && received == 0 => "nothing received yet".to_string(),
        _ if comparing(s) => format!("{received} received so far"),
        _ if s.received_nothing => "nothing received".to_string(),
        _ => counts(&s.stats),
    }
}

fn counts(stats: &Stats) -> String {
    let parts: Vec<String> = [
        (stats.changed, "changed"),
        (stats.added, "added"),
        (stats.removed, "removed"),
        (stats.failed, "failed"),
        (stats.unchanged, "unchanged"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, label)| format!("{n} {label}"))
    .collect();
    if parts.is_empty() { "nothing sent".to_string() } else { parts.join(", ") }
}

/// The comment's Markdown. `request` is the forge's short name for a pull request: `PR` (GitHub), `MR` (GitLab).
/// Every value in it is escaped ([`crate::md`]), a URL that isn't safe in a link is left out, and the body fits in
/// [`MAX_BODY`]: removed names give way first, then changed rows, each counted in the row that says how many more.
#[must_use]
pub fn render(suites: &[Suite], request: &str) -> String {
    render_with(suites, request, &HOSTED)
}

/// The hosted service's last line.
pub const FOOTER: &str = "Updated as builds change. Agents can review with VisualCI's MCP tools.";

/// What a comment calls a suite's run and a run with changes nobody has approved yet, and its last line, a fixed line
/// of the caller's (never escaped). Local VisualCI's comment has CI runs, not VisualCI builds, and says how to approve
/// on your machine.
#[derive(Debug, Clone, Copy)]
pub struct Words<'a> {
    /// "build": the suite's line links "[build #12](…)", and rows that don't fit point to "the build".
    pub run: &'a str,
    /// The status of a run with changes waiting: "waiting for review".
    pub pending: &'a str,
    /// The comment's last line.
    pub footer: &'a str,
}

/// The hosted service's words.
pub const HOSTED: Words<'static> = Words { run: "build", pending: "waiting for review", footer: FOOTER };

/// [`render`] in other [`Words`].
#[must_use]
pub fn render_with(suites: &[Suite], request: &str, words: &Words) -> String {
    let mut suites = suites.to_vec();
    loop {
        let body = render_all(&suites, request, words);
        if body.len() <= MAX_BODY {
            return body;
        }
        if let Some(s) = suites.iter_mut().rev().find(|s| !s.removed.is_empty()) {
            s.removed.pop();
            s.more_removed += 1;
        } else if let Some(s) = suites.iter_mut().rev().find(|s| !s.changes.is_empty()) {
            let dropped = s.changes.pop().is_some_and(|c| c.unstable);
            s.more_changes += 1;
            s.more_unstable += usize::from(dropped);
        } else {
            // Only the suites' own lines are left, each a few hundred characters: so many suites that some aren't
            // shown.
            let end = body[..body.floor_char_boundary(MAX_BODY - 200)].rfind('\n').unwrap_or(0);
            return format!("{}\n\n<sub>Cut short: see the {}s for the rest.</sub>", &body[..end], words.run);
        }
    }
}

fn render_all(suites: &[Suite], request: &str, words: &Words) -> String {
    let run = words.run;
    let mut out = vec![MARKER.to_string(), "### VisualCI".to_string(), String::new()];
    for s in suites {
        let suite = if s.name == "default" { String::new() } else { format!(" · {}", text(&s.name)) };
        // `visualci comment` run outside CI has neither a number nor a link: no "run 0"
        let build = match link(&s.url) {
            Some(u) => format!(" · [{run} #{}]({u})", s.number),
            None if s.number > 0 => format!(" · {run} {}", s.number),
            None => String::new(),
        };
        out.push(format!(
            "**{}**{suite}{build} · {} · {}",
            text(&s.project),
            counts_of(s),
            long_text(&status_line(s, words))
        ));
        if let Some(note) = s.review.as_ref().and_then(|r| r.note.as_deref()) {
            out.push(String::new());
            out.push(format!("> {}", long_text(note)));
        }
        if let Some(line) = &s.pr_vs_base {
            out.push(String::new());
            out.push(format!("This {request} vs base: {}", text(line)));
        }
        out.push(String::new());
        if !s.changes.is_empty() || s.more_changes > 0 {
            out.push("| Snapshot | What changed | Close-up: before → after |".to_string());
            out.push("| --- | --- | --- |".to_string());
            for c in &s.changes {
                out.push(change_row(c));
            }
            if s.more_changes > 0 {
                let unstable =
                    if s.more_unstable > 0 { format!(" ({} unstable)", s.more_unstable) } else { String::new() };
                let build = link(&s.url).map_or_else(|| format!("the {run}"), |u| format!("[the {run}]({u})"));
                out.push(format!("| and {} more{unstable} in {build} | | |", s.more_changes));
            }
            out.push(String::new());
            if s.more_unstable > 0 || s.changes.iter().any(|c| c.unstable) {
                out.push(format!("<sub>{UNSTABLE}</sub>"));
                out.push(String::new());
            }
        }
        if (!s.removed.is_empty() || s.more_removed > 0) && !comparing(s) {
            let mut names: Vec<String> = s.removed.iter().map(|n| code(n, false)).collect();
            if s.more_removed > 0 {
                names.push(format!("and {} more", s.more_removed));
            }
            out.push(format!("Removed: {}", names.join(", ")));
            out.push(String::new());
        }
    }
    out.push(format!("<sub>{}</sub>", words.footer));
    out.join("\n")
}

/// One changed snapshot's row: its name, state and links to the full images; its page with the changes boxed (or,
/// without a diff, the new image); and the close-up of its largest change.
fn change_row(c: &Change) -> String {
    let masked = match c.masked {
        0 => String::new(),
        1 => ", 1 masked area not compared".to_string(),
        n => format!(", {n} masked areas not compared"),
    };
    let unstable = if c.unstable { ", unstable" } else { "" };
    let mut name = format!("{} ({}{unstable}{masked})", code(&c.name, true), text(&c.state));
    if c.kind == "text" {
        return format!("| {name} | text, see the build | – |");
    }
    let (before, after) = (c.before.as_deref().and_then(link), c.after.as_deref().and_then(link));
    let links: Vec<String> = match (before, after) {
        (Some(b), Some(a)) => vec![format!("[before]({b})"), format!("[after]({a})")],
        (None, Some(a)) => vec![format!("[image]({a})")],
        (Some(b), None) => vec![format!("[before]({b})")],
        (None, None) => Vec::new(),
    };
    if !links.is_empty() {
        name.push_str(&format!("<br><sub>{}</sub>", links.join(" · ")));
    }
    let img = |u: &str, w: u32| format!("<img src=\"{u}\" width=\"{w}\">");
    let boxed = c.boxed.as_deref().and_then(link);
    let mut page = boxed.or(after).map_or_else(|| "–".to_string(), |u| img(u, 320));
    if c.text_only {
        page.push_str("<br><sub>The same pixels with other text: its text diff is in the build.</sub>");
    }
    if c.whole && boxed.is_some() {
        page.push_str("<br><sub>The whole image changed: before on the left, after on the right</sub>");
    }
    if c.moved && boxed.is_some() {
        page.push_str("<br><sub>Content below here moved</sub>");
    }
    if let (Some([first, last, height]), Some(_)) = (c.rows, boxed) {
        page.push_str(&format!(
            "<br><sub>Rows {}–{} of {}: the page is too tall to show whole.</sub>",
            thousands(i64::from(first) + 1),
            thousands(i64::from(last)),
            thousands(i64::from(height))
        ));
    }
    let closeup = match c.closeup.as_ref().map(|(b, a)| (link(b), link(a))) {
        Some((Some(b), Some(a))) => format!("{} {}", img(b, 160), img(a, 160)),
        _ => "–".to_string(),
    };
    format!("| {name} | {page} | {closeup} |")
}

/// The comment once its project is deleted: it replaces the builds and their images (which the purge deletes).
#[must_use]
pub fn render_deleted(project: &str, request: &str) -> String {
    [
        MARKER.to_string(),
        "### VisualCI".to_string(),
        String::new(),
        format!("**{}** was deleted on VisualCI, so this {request}'s builds won't be reviewed there.", text(project)),
    ]
    .join("\n")
}

/// Whether to post or update the pull request's comment: always when there's something to look at, or a comment to
/// update; when every suite is unchanged, only with the project's `comment_when_unchanged` on.
#[must_use]
pub fn posts(has_comment: bool, comment_when_unchanged: bool, suites: &[Suite]) -> bool {
    has_comment || comment_when_unchanged || !all_unchanged(suites)
}

/// Whether every suite's newest build has finished with nothing to look at: no changed, added, removed or failed
/// snapshots, and no error.
#[must_use]
pub fn all_unchanged(suites: &[Suite]) -> bool {
    suites.iter().all(|s| {
        s.state == "completed"
            && s.error.is_none()
            && s.stats.changed == 0
            && s.stats.added == 0
            && s.stats.removed == 0
            && s.stats.failed == 0
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stats {
    pub total: usize,
    pub unchanged: usize,
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
    pub ignored: usize,
    pub failed: usize,
    pub pending: usize,
    /// The "visualci.yml" item, when the build's settings hide more than its base's. Not counted in `total`.
    #[serde(default)]
    pub config: usize,
}

impl Stats {
    /// Everything that needs review: changed, added and removed snapshots, and a config change.
    #[must_use]
    pub fn changes(&self) -> usize {
        self.changed + self.added + self.removed + self.config
    }
}

/// One review as it's shown: what, by whom ([`by`]), the reviewer's note, how many snapshots and when.
#[derive(Clone, Debug, Serialize)]
pub struct Shown {
    pub action: String,
    pub by: String,
    pub note: Option<String>,
    pub snapshots: usize,
    pub created_at: String,
}

impl Shown {
    /// "approved by Claude Code for Ada Lovelace", for a status line.
    #[must_use]
    pub fn line(&self) -> String {
        let done = if self.action == "reject" { "rejected" } else { "approved" };
        format!("{done} by {}", self.by)
    }
}

/// The comment's hash, to skip posting a body the forge already shows: its images' signed URLs left out (their
/// signatures change with every render, and the images behind them don't).
#[must_use]
pub fn body_hash(body: &str) -> String {
    static SIGNED: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(https?://[^\s()<>\x22']+?)\?[^\s()<>\x22']*").unwrap());
    hex::encode(sha2::Sha256::digest(SIGNED.replace_all(body, "$1").as_bytes()))
}
