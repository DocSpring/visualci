#![allow(elided_lifetimes_in_paths)]
#![allow(clippy::wildcard_imports)]
pub use sea_orm_migration::prelude::*;
mod m20220101_000001_users;
mod m20261126_000001_visualci;
mod m20261130_000001_tokens_and_feedback;
mod m20261130_000002_credit_packs;
mod m20261130_000003_snapshot_formats;
mod m20261201_000001_config_file;
mod m20261201_000002_staff_plan;
mod m20261201_000003_build_warnings;
mod m20261201_000004_baselines;
mod m20261201_000005_baseline_provenance;
mod m20261201_000006_billing_problems;
mod m20261201_000007_oauth;
mod m20261201_000008_review_attribution;
mod m20261201_000009_drop_ai_summaries;
mod m20261201_000010_render_durations;
mod m20261201_000011_feedback_notified;
mod m20261201_000012_allow_empty;
mod m20261201_000013_admin;
mod m20261201_000014_onboarding;
mod m20261201_000015_signup_notified;
mod m20261201_000016_superseded;
mod m20261201_000017_forges;
mod m20261201_000018_device_logins;
mod m20261201_000019_gallery;
mod m20261201_000020_pr_comments;
mod m20261201_000021_public_projects;
mod m20261201_000022_comments;
mod m20261201_000023_gitlab;
mod m20261201_000024_gitlab_instances;
mod m20261201_000025_open_source_projects;
mod m20261201_000026_emails;
mod m20261202_000027_email_dismissed;
mod m20261202_000028_render_scope;
mod m20261202_000029_build_error_code;
mod m20261202_000030_stripe_order;
mod m20261202_000033_linked_by;
mod m20261202_000034_render_job_token;
mod m20261202_000035_invitation_for_user;
mod m20261202_000036_tokens_can_approve;
mod m20261202_000037_review_source;
mod m20261202_000038_matches_approved;
mod m20261202_000039_repository_id;
mod m20261202_000040_closed_builds;
mod m20261202_000041_build_creator;
mod m20261202_000042_build_groups;
mod m20261203_000046_waitlist;
mod m20261203_000047_empty_reason;
mod m20261203_000048_downloads;
mod m20261203_000049_comment_when_unchanged;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20220101_000001_users::Migration),
            Box::new(m20261126_000001_visualci::Migration),
            Box::new(m20261130_000001_tokens_and_feedback::Migration),
            Box::new(m20261130_000002_credit_packs::Migration),
            Box::new(m20261130_000003_snapshot_formats::Migration),
            Box::new(m20261201_000001_config_file::Migration),
            Box::new(m20261201_000002_staff_plan::Migration),
            Box::new(m20261201_000003_build_warnings::Migration),
            Box::new(m20261201_000004_baselines::Migration),
            Box::new(m20261201_000005_baseline_provenance::Migration),
            Box::new(m20261201_000006_billing_problems::Migration),
            Box::new(m20261201_000007_oauth::Migration),
            Box::new(m20261201_000008_review_attribution::Migration),
            Box::new(m20261201_000009_drop_ai_summaries::Migration),
            Box::new(m20261201_000010_render_durations::Migration),
            Box::new(m20261201_000011_feedback_notified::Migration),
            Box::new(m20261201_000012_allow_empty::Migration),
            Box::new(m20261201_000013_admin::Migration),
            Box::new(m20261201_000014_onboarding::Migration),
            Box::new(m20261201_000015_signup_notified::Migration),
            Box::new(m20261201_000016_superseded::Migration),
            Box::new(m20261201_000017_forges::Migration),
            Box::new(m20261201_000018_device_logins::Migration),
            Box::new(m20261201_000019_gallery::Migration),
            Box::new(m20261201_000020_pr_comments::Migration),
            Box::new(m20261201_000021_public_projects::Migration),
            Box::new(m20261201_000022_comments::Migration),
            Box::new(m20261201_000023_gitlab::Migration),
            Box::new(m20261201_000024_gitlab_instances::Migration),
            Box::new(m20261201_000025_open_source_projects::Migration),
            Box::new(m20261201_000026_emails::Migration),
            Box::new(m20261202_000027_email_dismissed::Migration),
            Box::new(m20261202_000028_render_scope::Migration),
            Box::new(m20261202_000029_build_error_code::Migration),
            Box::new(m20261202_000030_stripe_order::Migration),
            Box::new(m20261202_000033_linked_by::Migration),
            Box::new(m20261202_000034_render_job_token::Migration),
            Box::new(m20261202_000035_invitation_for_user::Migration),
            Box::new(m20261202_000036_tokens_can_approve::Migration),
            Box::new(m20261202_000037_review_source::Migration),
            Box::new(m20261202_000038_matches_approved::Migration),
            Box::new(m20261202_000039_repository_id::Migration),
            Box::new(m20261202_000040_closed_builds::Migration),
            Box::new(m20261202_000041_build_creator::Migration),
            Box::new(m20261202_000042_build_groups::Migration),
            Box::new(m20261203_000046_waitlist::Migration),
            Box::new(m20261203_000047_empty_reason::Migration),
            Box::new(m20261203_000048_downloads::Migration),
            Box::new(m20261203_000049_comment_when_unchanged::Migration),
            // inject-above (do not remove this comment)
        ]
    }
}
