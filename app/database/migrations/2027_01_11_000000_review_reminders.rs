//! Review reminders (sc-12356): a build whose changes have waited 15 minutes for a review is named to the people who
//! can approve it, by email and in the project's Slack channel (`notify::review_reminders`).
//!
//! - `users.email_review_waiting`: each person's switch for the reminder emails, on by default.
//! - `projects.review_reminders`: the project's switch for both, on by default; `slack_webhook_enc`, its Slack incoming
//!   webhook URL, encrypted with `APP_KEY` (the URL alone lets anyone post to the channel).
//! - `review_reminders`: one row per reminder, naming the pull request (or branch) it was `about` and its build: a pull
//!   request gets at most one in any 24 hours.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE users ADD COLUMN email_review_waiting boolean NOT NULL DEFAULT true;
ALTER TABLE projects ADD COLUMN review_reminders boolean NOT NULL DEFAULT true, ADD COLUMN slack_webhook_enc text;
CREATE TABLE review_reminders (
    id bigserial PRIMARY KEY,
    project_id bigint NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    build_id bigint REFERENCES builds (id) ON DELETE SET NULL,
    about text NOT NULL,
    emails integer NOT NULL DEFAULT 0,
    slack boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX review_reminders_about ON review_reminders (about, created_at);
CREATE INDEX review_reminders_created ON review_reminders (created_at);
";
