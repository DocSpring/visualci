//! Gallery versions (sc-9563): a project that reports a release (`visualci release v2.0.0`) keeps what its gallery
//! published at that commit, for good, at its own URLs (`/g/<org>/<project>@<key>.json`). A version's rows never
//! change once recorded, except that a thumbnail made after it is filled in. Its screenshots and thumbnails are blobs
//! these rows keep: retention and project deletion leave a blob a row names alone.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE gallery_versions (
    id bigserial PRIMARY KEY,
    project_id bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    key text NOT NULL,
    label text NOT NULL,
    commit_sha text NOT NULL,
    released_at timestamp with time zone NOT NULL,
    groups jsonb NOT NULL,
    created_at timestamp with time zone NOT NULL DEFAULT now(),
    UNIQUE (project_id, key)
);
CREATE TABLE gallery_version_items (
    version_id bigint NOT NULL REFERENCES gallery_versions(id) ON DELETE CASCADE,
    position integer NOT NULL,
    group_name text NOT NULL,
    name text NOT NULL,
    platform text NOT NULL,
    path text NOT NULL,
    sha256 text NOT NULL,
    content_type text NOT NULL,
    width integer,
    height integer,
    bytes bigint NOT NULL,
    since text NOT NULL,
    thumb_wanted boolean NOT NULL,
    thumb_sha256 text,
    thumb_width integer,
    thumb_height integer,
    thumb_bytes bigint,
    PRIMARY KEY (version_id, path)
);
CREATE INDEX gallery_version_items_sha256 ON gallery_version_items (sha256);
CREATE INDEX gallery_version_items_thumb_sha256 ON gallery_version_items (thumb_sha256);
";
