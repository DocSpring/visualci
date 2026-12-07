//! Onboarding events (`crate::onboarding`): each step of a new organization's setup, and each sign that someone is
//! stuck, recorded once under its key and posted to the team's webhook. `sent_at` is null until the webhook took it.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE onboarding_events (
  key text PRIMARY KEY,
  kind text NOT NULL,
  subject text NOT NULL,
  summary text NOT NULL,
  created_at timestamp with time zone NOT NULL DEFAULT now(),
  sent_at timestamp with time zone,
  attempts integer NOT NULL DEFAULT 0,
  last_error text
);
CREATE INDEX onboarding_events_unsent ON onboarding_events (created_at) WHERE sent_at IS NULL;
";
