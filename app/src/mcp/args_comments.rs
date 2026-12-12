//! The comment tools' arguments: listing, posting, editing, deleting and resolving review comments.

use schemars::JsonSchema;
use serde::Deserialize;

use super::args::BuildRef;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListCommentsArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// A build: its branch's threads are listed (threads follow the branch).
    pub build: BuildRef,
    /// Only this snapshot's threads (its name, or its id from `get_build`).
    #[serde(default, deserialize_with = "crate::domain::snapshot_names::deserialize_opt")]
    pub snapshot: Option<String>,
    #[serde(default)]
    pub platform: String,
    /// Also resolved threads. Default: open ones only.
    #[serde(default)]
    pub include_resolved: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PostCommentArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The build being looked at.
    pub build: BuildRef,
    /// To reply: the thread's id. Leave out to start a thread.
    pub thread: Option<String>,
    /// To start a thread: the snapshot's name (or its id from `get_build`).
    #[serde(default, deserialize_with = "crate::domain::snapshot_names::deserialize_opt")]
    pub snapshot: Option<String>,
    #[serde(default)]
    pub platform: String,
    /// The page's position (from `get_snapshot`); leave out for the whole snapshot.
    pub page: Option<i32>,
    /// `head` (the new image, the default) or `base`.
    pub side: Option<String>,
    /// Where on the image: `{"kind": "image"}` (the default), `{"kind": "point", "x": 410, "y": 96}` or
    /// `{"kind": "box", "x": 120, "y": 80, "w": 300, "h": 140}`, in pixels of that side's image from its top left:
    /// the same units as `regions` in `get_snapshot`, so a region can be pinned as it is.
    pub anchor: Option<crate::domain::comments::Anchor>,
    /// Markdown.
    pub body: String,
    /// Your own name (your session or tab), when several agents share one token: shown as "<agent> for <person>".
    pub agent: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentIdArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The comment's id.
    pub comment: String,
    /// The new text (Markdown), for `update_comment`.
    pub body: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ResolveArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The thread's id.
    pub thread: String,
    /// `false` reopens it. Default `true`.
    pub resolved: Option<bool>,
    /// Your own name (your session or tab), when several agents share one token: shown as "<agent> for <person>".
    pub agent: Option<String>,
}
