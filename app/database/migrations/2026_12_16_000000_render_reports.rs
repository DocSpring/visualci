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
ALTER TABLE renders DROP CONSTRAINT renders_state_check;
ALTER TABLE renders ADD CONSTRAINT renders_state_check
    CHECK (state = ANY (ARRAY['queued'::text, 'rendering'::text, 'verifying'::text, 'done'::text, 'failed'::text]));
";
