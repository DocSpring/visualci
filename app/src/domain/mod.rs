//! VisualCI's domain: builds, snapshots, baselines and the rules between them (sc-8900, the data side), on the
//! models in `crate::models`.

pub mod approver_lists;
pub mod approvers;
pub mod arrivals;
pub mod badges;
pub mod baselines;
pub mod blob_previews;
pub mod blobs;
pub mod build_settings;
pub mod builds;
pub mod bundle_store;
pub mod bundles;
pub mod carried_approvals;
mod carried_chain;
pub mod change_groups;
pub mod changeset;
pub mod ci_jobs;
pub mod cigen_account;
pub mod cigen_store;
pub mod closing;
pub mod comments;
pub mod compare;
pub mod compare_images;
pub mod composition;
pub mod composition_text;
pub mod config_keys;
pub mod credit_overrides;
pub mod credits;
pub mod demo;
pub mod derived;
pub mod detail;
pub mod diffs;
pub mod downloads;
mod drift;
pub mod environments;
pub mod feedback;
pub mod feedback_events;
mod file_rows;
pub mod flaky;
pub mod gallery;
pub mod gallery_cache;
pub mod gallery_documents;
pub mod gallery_manifest;
pub mod gallery_purge;
pub mod gallery_thumbs;
pub mod gallery_titles;
pub mod gallery_versions;
pub mod groups;
pub mod inherited;
pub mod lenient;
pub mod log_redaction;
pub mod logs;
pub mod matched;
pub mod matching;
pub mod merge_queue;
pub mod not_carried;
pub mod on_main;
pub mod outage;
pub mod page_exceptions;
pub mod page_undo;
pub mod pages;
pub mod processing;
pub mod project_deletion;
pub mod project_settings;
pub mod project_webhooks;
pub mod projects;
pub mod quotas;
pub mod rejections;
pub mod renders;
pub mod reruns;
pub mod retention;
pub mod retolerate;
pub mod retries;
pub mod review_notes;
pub mod reviews;
pub mod run_marks;
pub mod runner_os;
pub mod shutdown;
pub mod slack;
pub mod snapshot_history;
pub mod snapshot_names;
pub mod snapshots;
pub mod structure;
pub mod summary;
pub mod unstable;
pub mod waiting;

/// `Box::pin(make())`, with the future built in this function's stack frame rather than the caller's.
///
/// A debug build gives every temporary of an async fn its own slot in its poll's stack frame, a future it boxes at once
/// included, so an async fn that awaits many steps has a frame the size of all of them. Built here, the caller's frame
/// holds a pointer. Tests run queued jobs and event listeners inline (a sync queue), so a build's processing runs inside
/// the request that finalized it, and a merge commit's build inside its pull request's (`processing::finished`): use
/// this for the steps on that path, which overflowed the test threads' 2 MB stacks when they were built in place.
pub fn boxed<F: std::future::Future>(make: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
    Box::pin(make())
}
