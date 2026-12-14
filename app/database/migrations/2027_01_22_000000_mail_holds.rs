//! Postmark's bounce webhook (`notify::bounces`, 14 Dec 2026): `mail_holds` has a row for each address something
//! happened to. `stopped` (`bounced` or `complained`) keeps everything but security emails from it; `paused_until`, set
//! after three transient bounces in a row, keeps optional emails from it until then. `bounce_id` is the last bounce
//! recorded (Postmark retries a delivery: the same ID changes nothing), and what "Send again" reactivates.
//!
//! The outbox now emails only verified addresses. Users whose address came from a forge sign-in were verified by the
//! forge, but accounts made before sign-in recorded it have none: they're marked verified from when they were created,
//! so the rule doesn't stop their mail (production's first account, 3 Dec 2026). Placeholder addresses
//! (`@users.noreply.<forge>.visualci.com`, an account with no trusted address) stay unverified.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE mail_holds (
    address text PRIMARY KEY,
    stopped text CHECK (stopped IN ('bounced', 'complained')),
    stopped_at timestamptz,
    bounce_id bigint,
    reason text,
    transient_streak integer NOT NULL DEFAULT 0,
    paused_until timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
UPDATE users SET email_verified_at = created_at
 WHERE email_verified_at IS NULL
   AND email NOT LIKE '%@users.noreply.%.visualci.com'
   AND EXISTS (SELECT 1 FROM identities i WHERE i.user_id = users.id);
";
