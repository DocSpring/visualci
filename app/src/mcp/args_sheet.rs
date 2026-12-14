//! `contact_sheet`'s arguments.

use schemars::JsonSchema;
use serde::Deserialize;

use super::args::BuildRef;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ContactSheetArgs {
    /// `org/project`. Optional with a project token.
    pub project: Option<String>,
    /// The build number or id.
    pub build: BuildRef,
    /// Which snapshots, by state: comma-separated, from `changed`, `added`, `removed`, `unchanged`, `ignored`
    /// (default `changed,added`).
    pub states: Option<String>,
    /// Only these snapshots, by name, whatever their state (`states` is then ignored). Names the build hasn't got are
    /// listed in `not_found`.
    pub names: Option<Vec<String>>,
    /// Only snapshots with this review in this build (a change with `approved_elsewhere` is still `pending`).
    pub review: Option<crate::mcp::review_filter::ReviewFilter>,
    /// Skip this many (for the next sheet). Default 0.
    pub offset: Option<u32>,
    /// How many per sheet, at most 48. Default 24.
    pub limit: Option<u32>,
    /// Thumbnails per row, 1 to 8. Default 4.
    pub columns: Option<u32>,
    /// `sheet` (the default): the grid as one image. `links`: no image, and each snapshot gets week-long links to its
    /// first page's images (`head`, and `base` when changed or removed) with their sizes in bytes, to save and check.
    pub images: Option<String>,
    /// `change` (the default): the largest change first, then added and removed. `name`: by name.
    #[serde(default)]
    pub order: crate::domain::detail::ReviewOrder,
}
