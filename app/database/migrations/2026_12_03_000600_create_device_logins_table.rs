use laravel::db::AnyTransaction;

/// `visualci login`'s device-code sign-in (ported as today's): the device code is stored hashed; a code gives one
/// token, once.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE device_logins (
           id BIGSERIAL PRIMARY KEY,
           device_code_hash TEXT NOT NULL UNIQUE,
           user_code TEXT NOT NULL UNIQUE,
           -- What's asking, shown on the approval page: \"visualci CLI on ada-laptop\".
           client_name TEXT NOT NULL,
           -- Who asked for it (behind the trusted proxies, the address they report), shown on the approval page and
           -- counted for the per-address limit.
           requester_ip TEXT,
           last_polled_at TIMESTAMPTZ,
           user_id BIGINT REFERENCES users(id) ON DELETE CASCADE,
           approved_at TIMESTAMPTZ,
           denied_at TIMESTAMPTZ,
           -- When the CLI collected its token.
           consumed_at TIMESTAMPTZ,
           expires_at TIMESTAMPTZ NOT NULL,
           created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE INDEX device_logins_requester ON device_logins (requester_ip, created_at);",
    )
    .unprepared()
    .await?;
    Ok(())
}
