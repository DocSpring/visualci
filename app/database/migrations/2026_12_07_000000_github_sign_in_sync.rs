//! A GitHub sign-in's installations and repositories are listed after it, by a queued job (`forge::sign_in_sync`), not
//! in the callback (4 Dec 2026: the callback took 6.3 s listing them before it redirected).
//!
//! - `users.github_sync_requested_at`: when their last GitHub sign-in asked for the listing.
//! - `users.github_synced_at`: when the job that last finished started; the listing is still coming while it's older
//!   than the request.
//! - `users.github_sync_error`: why the last listing failed, if it did.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
ALTER TABLE users
    ADD COLUMN github_sync_requested_at TIMESTAMPTZ,
    ADD COLUMN github_synced_at TIMESTAMPTZ,
    ADD COLUMN github_sync_error TEXT;
-- The listings still coming, for /status
CREATE INDEX users_github_sync_waiting ON users (github_sync_requested_at)
    WHERE github_synced_at IS NULL OR github_synced_at < github_sync_requested_at;
";
