//! Every integration test of the app, in one test binary.
//!
//! Each file in `tests/` used to be its own binary: 53 links of the whole app on every run, then Cargo ran them one
//! after another. Here they're modules of one crate, linked once, and their tests all run in parallel, which Laravel
//! Rust's tests support (each gets its own application and, with `refresh_database`, its own database).
//!
//! A file whose tests need a process of their own (a per-process counter or service built from the first test's
//! settings, the live-updates listener started on the first caller's runtime) stays its own binary, as a `[[test]]` in
//! Cargo.toml: live, live_limits, mcp_hosts and proxies. The MCP services here take their allowed hosts from the first
//! test that reaches them, so a test that needs other hosts (`mcp.visualci.test`, `VISUALCI_MCP_HOSTS`) goes there too.
//!
//! A new test file goes in the list below or in Cargo.toml: `every_test_file_is_listed` fails unless it's in exactly
//! one, since Cargo no longer finds test files by itself (`autotests = false`).
//! `cargo test -p visualci-app <file>::` runs one file's tests.

mod cigen_support;
mod github_key;
mod golden;
mod mail_holds;
mod mcp_listen;
mod oauth_client;
mod office_renders;
mod upload_token_checks;

mod abuse;
mod allowance_period;
mod api_builds;
mod app_head;
mod app_shell;
mod approvers;
mod assets;
mod auth;
mod automatic_packs;
mod badges;
mod baselines;
mod billing;
mod billing_branches;
mod body_deadline;
mod branches;
mod build_forge_links;
mod bundle_uploads;
mod carried_steps;
mod change_groups;
#[path = "support/ci_builds.rs"]
mod ci_builds;
mod cigen_account;
mod cigen_client;
mod cigen_conformance;
mod cigen_promotion;
mod cigen_store;
mod composition;
mod composition_text;
mod config_carry;
mod contention;
mod credit_overrides;
mod credits;
mod db_outage;
mod demo;
mod derived;
mod device;
mod downloads;
mod drift;
mod emails;
mod feedback_events;
mod fingerprints;
mod flaky;
mod forge_client;
mod forge_events;
mod forge_reports;
mod forge_sync;
mod forgejo;
mod fork_builds;
mod gallery;
mod gallery_documents;
mod gallery_limit;
mod gallery_titles;
mod github_calls;
mod github_link_lost;
mod gitlab_add;
mod gitlab_instance_projects;
mod gitlab_instances;
mod gitlab_sync;
mod gitlab_webhook;
mod groups;
mod hosts;
mod import_retry;
mod installations;
mod invitations;
mod link;
mod live_streams;
mod load;
mod masks;
mod matched;
mod mcp;
mod mcp_admin;
mod mcp_admin_logs;
mod mcp_admin_projects;
mod mcp_uploads;
mod me;
mod memberships;
mod merge_queue;
mod not_carried;
mod oauth;
mod oidc_builds;
mod oidc_first_run;
mod on_main;
mod onboarding;
mod open_source_gitlab;
mod org_billing_email;
mod org_settings;
mod organizations;
mod orgs;
mod own_branch_carry;
mod page_positions;
mod page_selection;
mod pdf_text_masks;
mod pr_comment_images;
mod pr_text;
mod pricing_catalogue;
mod processing;
mod processing_lock;
mod project_deletion;
mod project_webhooks;
mod redelivery_retries;
mod reject_nothing;
mod rejections;
mod render_turns;
mod renderer;
mod renderer_empty;
mod renderer_encrypted;
mod renderer_port;
mod renderer_redraws;
mod repository_reach;
mod rerun_jobs;
mod rerun_reopen;
mod reruns;
mod retention;
mod retries;
mod review_reminders;
mod rollouts;
mod runner_os;
mod scaffold;
mod scheduler_pool;
mod screenshots_seed;
mod self_hosting;
mod setup;
mod shown_regions;
mod sign_in;
mod snapshot_history;
mod staff;
mod staff_commands;
mod stale_checks;
mod status_waits;
mod storage;
mod storage_blobs;
mod summaries;
mod sweep;
mod timeouts;
mod tokens;
mod ui;
mod webhook_body;
mod webhook_senders;
mod webhook_stall;
mod webhooks;

#[test]
fn every_test_file_is_listed() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let listed = include_str!("all.rs");
    let own_binaries = include_str!("../Cargo.toml");
    let mut wrong = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let is_module = path.extension().is_some_and(|e| e == "rs") || path.join("mod.rs").is_file();
        let Some(module) = path.file_stem().and_then(|s| s.to_str()).filter(|_| is_module) else { continue };
        let in_all = listed.lines().any(|line| line == format!("mod {module};"));
        let own_binary = own_binaries.lines().any(|line| line == format!("path = \"tests/{module}.rs\""));
        if module != "all" && in_all == own_binary {
            wrong.push(module.to_owned());
        }
    }
    assert!(wrong.is_empty(), "list each of these once, in tests/all.rs or as a [[test]] in Cargo.toml: {wrong:?}");
}
