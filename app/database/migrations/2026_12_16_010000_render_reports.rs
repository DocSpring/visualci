//! A render's report is accepted at once and checked in a job (`jobs::finish_render`): `complete` stores the pages it
//! reported in `report` and moves the render to `verifying`, and the job checks the page images in the blob store,
//! records the pages and wakes the builds waiting on it. Before, `complete` downloaded and hashed every page image in
//! the request, and a 144-page PDF ran past the web server's 30 s limit (5 Dec 2026, render 798).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
-- The pages and document fingerprint a renderer reported, while the render is `verifying`; NULL otherwise.
ALTER TABLE renders ADD COLUMN report jsonb;
-- When the report was accepted: a render still `verifying` an hour on fails.
ALTER TABLE renders ADD COLUMN reported_at timestamp with time zone;
-- When the sweep last queued the check again: at most once per renders::VERIFY_RECHECK_SECONDS.
ALTER TABLE renders ADD COLUMN verify_checked_at timestamp with time zone;
-- Until when a renders.finish run holds the render: a second run while one works does nothing.
ALTER TABLE renders ADD COLUMN finishing_until timestamp with time zone;
ALTER TABLE renders DROP CONSTRAINT renders_state_check;
ALTER TABLE renders ADD CONSTRAINT renders_state_check
    CHECK (state = ANY (ARRAY['queued'::text, 'rendering'::text, 'verifying'::text, 'done'::text, 'failed'::text]))
    NOT VALID;
ALTER TABLE renders VALIDATE CONSTRAINT renders_state_check;
DROP INDEX renders_queue;
CREATE INDEX renders_queue ON renders USING btree (state, id)
    WHERE (state = ANY (ARRAY['queued'::text, 'rendering'::text, 'verifying'::text]));
";
