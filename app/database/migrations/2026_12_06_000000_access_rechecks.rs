//! Bounded webhook work now that the GitHub App is public (sc-9144).
//!
//! `access_rechecks` is the people a webhook asked to recheck, waiting for the next `RecheckAccess` run: deliveries
//! add to it, and one debounced run reads every linked repository's collaborators once for all of them, instead of
//! once per delivery. `/status` says how long the oldest has waited.
//!
//! `projects_forge_installation` finds an installation's projects, which every delivery asks (whether anyone has
//! claimed the installation) and a team change rechecks.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r#"
CREATE TABLE access_rechecks (
    user_id BIGINT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    queued_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX projects_forge_installation ON projects (forge_installation) WHERE forge_installation IS NOT NULL;
"#;
