use laravel::db::AnyTransaction;

/// "How did you hear about VisualCI?" (asked once after sign-up), ported as today's.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE users
           ADD COLUMN heard_about_pending BOOLEAN NOT NULL DEFAULT false,
           ADD COLUMN heard_about_source TEXT,
           ADD COLUMN heard_about_detail TEXT;
         CREATE INDEX users_signup_unnotified ON users (id) WHERE signup_notified_at IS NULL;",
    )
    .unprepared()
    .await?;
    Ok(())
}
