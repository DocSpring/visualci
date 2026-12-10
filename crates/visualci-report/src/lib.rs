//! What VisualCI shows about a build outside its web app: the pull request comment's Markdown ([`comment`]) and its
//! images ([`images`], [`whole`], encoded by [`encode`]). Shared by the hosted service and Local VisualCI's GitHub
//! Action, so both post the same comment.

pub mod comment;
pub mod encode;
pub mod images;
pub mod md;
pub mod whole;

use visualci_core::diff::Region;

/// A changed page's comment images and how they show it.
#[derive(Debug, Clone)]
pub struct PageImages {
    /// The page with its changes boxed, or, when `whole`, its before and after side by side.
    pub boxed: images::Encoded,
    /// The before and after close-ups of its largest change.
    pub closeup: Option<(images::Encoded, images::Encoded)>,
    /// Content moved: only the band where it starts is boxed ([`images::Images::moved`]).
    pub moved: bool,
    /// The rows a page too tall to show whole shows ([`images::Images::rows`]).
    pub rows: Option<[u32; 3]>,
    /// The whole image changed ([`whole::render`]).
    pub whole: bool,
}

/// A changed page's comment images, from its diff `overlay` (or its new image when there's none), its `base` and
/// `head` images and the diff's `regions`: before and after side by side when the whole image changed (sc-11293),
/// otherwise the boxed page and its close-up ([`images::render`]). `None` when the images won't decode within the
/// budget. It may decode a whole image: the hosted service holds `image_hash::lock_whole_decodes` around it.
#[must_use]
pub fn page(overlay: &[u8], base: Option<&[u8]>, head: Option<&[u8]>, regions: &[Region]) -> Option<PageImages> {
    if let Some(pair) = whole::render(base, head, regions) {
        return Some(PageImages { boxed: pair, closeup: None, moved: false, rows: None, whole: true });
    }
    let i = images::render(overlay, base, head, regions)?;
    Some(PageImages { boxed: i.boxed, closeup: i.closeup, moved: i.moved, rows: i.rows, whole: false })
}
