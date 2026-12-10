//! What VisualCI shows about a build outside its web app: the pull request comment's Markdown ([`comment`]) and its
//! images ([`images`], [`whole`], encoded by [`encode`]). Shared by the hosted service and Local VisualCI's GitHub
//! Action, so both post the same comment.

pub mod comment;
pub mod encode;
pub mod images;
pub mod md;
pub mod whole;
