//! Columns the renderer API, retention and the gallery need (#81's review):
//!
//! - `blobs.deleting`: retention marks a blob before deleting its object, and deletes the row only while it's still
//!   marked. Registering the hash again clears the mark (and has the file uploaded again), so a build reusing a file
//!   while a prune runs keeps it.
//! - `renders.uploads`: the PNGs a render uploaded through its own uploads, by hash: `"blob"` for one it uploaded to
//!   the blob itself, `"proof"` for one already stored, which it uploaded to a proof key instead. Completing the render
//!   may name only these as page images, so a renderer can't name another tenant's PNG by its hash.
//! - `renders.used_at`: when a snapshot last reused the render. Retention leaves a recently reused render's images and
//!   texts alone, since the build reusing it isn't in the prune's keep sets.
//! - `projects.gallery_urls`: the gallery URLs last purged as published, so a screenshot that drops out of the gallery
//!   is purged too.
//! - `gallery_purge_failures`: purges that used up their retries, counted in `/status`.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
ALTER TABLE blobs ADD COLUMN deleting boolean DEFAULT false NOT NULL;
CREATE INDEX blobs_deleting ON blobs USING btree (sha256) WHERE deleting;

ALTER TABLE renders ADD COLUMN uploads jsonb DEFAULT '{}'::jsonb NOT NULL;
ALTER TABLE renders ADD COLUMN used_at timestamp with time zone;
CREATE INDEX renders_used_at ON renders USING btree (used_at) WHERE used_at IS NOT NULL;

ALTER TABLE projects ADD COLUMN gallery_urls jsonb DEFAULT '[]'::jsonb NOT NULL;

CREATE TABLE gallery_purge_failures (
    id bigserial PRIMARY KEY,
    project_id bigint REFERENCES projects(id) ON DELETE CASCADE,
    build_id bigint REFERENCES builds(id) ON DELETE SET NULL,
    urls jsonb NOT NULL,
    error text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);
CREATE INDEX gallery_purge_failures_created ON gallery_purge_failures USING btree (created_at);
";
