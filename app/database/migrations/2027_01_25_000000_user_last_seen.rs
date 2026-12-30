//! When each person was last seen signed in (`users.last_seen_at`), for the staff tools (`find_user`): the sign-in
//! sessions hold it too, but the daily sweep (`auth::device::sweep_sessions`) deletes idle ones, so a newcomer who
//! stopped a week ago had no answer. The framework writes a session's `last_activity` on each request it serves, so a
//! trigger on that write copies it to the user, at most once every five minutes per person: no write of its own on a
//! request. Filled in from the newest session each person has now. Sessions store UTC without a zone.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE users ADD COLUMN last_seen_at timestamp with time zone;
UPDATE users u SET last_seen_at = s.at AT TIME ZONE 'UTC'
  FROM (SELECT user_id, max(last_activity) AS at FROM sessions WHERE user_id IS NOT NULL GROUP BY user_id) s
  WHERE s.user_id = u.pid;
CREATE FUNCTION users_last_seen() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  UPDATE users SET last_seen_at = NEW.last_activity AT TIME ZONE 'UTC'
    WHERE pid = NEW.user_id
      AND (last_seen_at IS NULL OR last_seen_at < (NEW.last_activity AT TIME ZONE 'UTC') - interval '5 minutes');
  RETURN NULL;
END
$$;
CREATE TRIGGER sessions_last_seen AFTER INSERT OR UPDATE OF last_activity ON sessions
  FOR EACH ROW WHEN (NEW.user_id IS NOT NULL) EXECUTE FUNCTION users_last_seen();
";
