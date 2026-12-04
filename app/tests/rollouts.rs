//! Rollouts: migrations run before the new release's pods start, so the previous release serves against the new
//! schema for a few seconds. Its queries must keep working when a migration adds a column (4 Dec 2026, #178's
//! rollout: a pooled connection's prepared `select "builds".*` failed with "cached plan must not change result type").

use app::models::Build;
use laravel::db;
use laravel::testing::prelude::*;

#[laravel::test]
async fn a_server_keeps_reading_a_table_after_a_migration_adds_a_column(_app: Application) -> laravel::Result<()> {
    // The same query the build create path runs, before and after the column appears.
    let read = || async { Build::query().filter(Build::id.eq(0)).first().await };
    for _ in 0..3 {
        read().await?;
    }
    db::query!("ALTER TABLE builds ADD COLUMN rollout_probe TEXT").update().await?;
    read().await.map_err(|e| laravel::Error::msg(format!("after a column was added: {e}")))?;
    Ok(())
}
