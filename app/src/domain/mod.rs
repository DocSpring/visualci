//! VisualCI's domain: builds, snapshots, baselines and the rules between them (sc-8900, the data side), on the
//! models in `crate::models`.

pub mod baselines;
pub mod blobs;
pub mod build_settings;
pub mod builds;
pub mod compare;
pub mod credits;
pub mod diffs;
pub mod environments;
pub mod groups;
pub mod lenient;
pub mod matching;
pub mod pages;
pub mod processing;
pub mod projects;
pub mod renders;
pub mod snapshots;
pub mod detail;
pub mod comments;
pub mod reviews;
pub mod inherited;
pub mod summary;
pub mod changeset;
