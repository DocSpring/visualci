//! Bundle uploads (sc-8868 part 3): a client with many new files sends them as one tar.zst, named by their SHA-256, to
//! one presigned URL; a job unpacks it, checking every file against its hash, and stores each as a blob. `entries` is
//! what the client declared (`[{sha256, size}]`): nothing else in the bundle is kept. `state`: pending (declared, the
//! URL handed out), uploaded (the client said it's there, with the declared size), unpacking, done, failed (`error`
//! says why, and the build fails with it), expired (never completed, or its object cleaned up). `attempts` counts
//! unpackings the store stopped part-way (a transient error): the bundle goes back to uploaded until the third.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE bundle_uploads (
    id bigserial PRIMARY KEY,
    pid uuid NOT NULL UNIQUE,
    build_id bigint NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
    object_key text NOT NULL,
    entries jsonb NOT NULL,
    files integer NOT NULL,
    compressed_bytes bigint NOT NULL,
    unpacked_bytes bigint NOT NULL,
    state text DEFAULT 'pending'::text NOT NULL,
    error text,
    attempts integer DEFAULT 0 NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);
CREATE INDEX bundle_uploads_build ON bundle_uploads USING btree (build_id, state);
CREATE INDEX bundle_uploads_open ON bundle_uploads USING btree (state, updated_at) WHERE object_key <> '';
";
