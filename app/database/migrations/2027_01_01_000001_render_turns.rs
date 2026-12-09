//! When each organization, project and build was last handed a render (9 Dec 2026): claims take turns in that order,
//! the one served longest ago first (`domain::renders::claim`), so a one-page build behind a replay of thousands of
//! renders is drawn next, not after them. `kind` is `organization`, `project` or `build`; the sweep drops rows not
//! served for a day.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE render_turns (
  kind text NOT NULL,
  id bigint NOT NULL,
  served_at timestamptz NOT NULL,
  PRIMARY KEY (kind, id)
);
CREATE INDEX render_turns_served_at ON render_turns USING btree (served_at);
";
