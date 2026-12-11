//! Forgejo and Gitea as a forge (sc-8518): Codeberg, and servers organizations add.
//!
//! - Memberships may come from Forgejo (`source = 'forgejo'`).
//! - A Forgejo sign-in's refresh token is stored sealed with the app key (`identities.refresh_token_enc`): Forgejo
//!   lets only a repository's admins read someone else's permission, so the hourly recheck reads each person's own
//!   repositories with it. `refresh_failed_at` is when it stopped working (revoked, expired), until they sign in again.
//! - An organization's own server may be a Forgejo (`gitlab_instances.forge`).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
-- squawk-ignore ban-drop-constraint
ALTER TABLE memberships DROP CONSTRAINT memberships_source_check;
-- Added unchecked here, under this transaction's lock; the next migration validates it outside a transaction, which
-- doesn't block writes.
ALTER TABLE memberships ADD CONSTRAINT memberships_source_check
  CHECK (source = ANY (ARRAY['created', 'invite', 'staff', 'github', 'gitlab', 'forgejo']))
  NOT VALID;
ALTER TABLE identities ADD COLUMN refresh_token_enc text;
ALTER TABLE identities ADD COLUMN refresh_failed_at timestamptz;
ALTER TABLE gitlab_instances ADD COLUMN forge text NOT NULL DEFAULT 'gitlab' CHECK (forge IN ('gitlab', 'forgejo'));
";
