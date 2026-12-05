//! VisualCI's domain: builds, snapshots, baselines and the rules between them (sc-8900, the data side), on the
//! models in `crate::models`.

pub mod baselines;
pub mod blobs;
pub mod build_settings;
pub mod builds;
pub mod bundles;
pub mod carried_approvals;
pub mod changeset;
pub mod comments;
pub mod compare;
pub mod credit_overrides;
pub mod credits;
pub mod demo;
pub mod detail;
pub mod diffs;
pub mod downloads;
pub mod environments;
pub mod feedback;
pub mod gallery;
pub mod gallery_thumbs;
pub mod groups;
pub mod inherited;
pub mod lenient;
pub mod matching;
pub mod pages;
pub mod processing;
pub mod project_deletion;
pub mod projects;
pub mod renders;
pub mod reruns;
pub mod retention;
pub mod reviews;
pub mod shutdown;
pub mod snapshots;
pub mod summary;
