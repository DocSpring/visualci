//! Gallery thumbnails (sc-9484): a 640 px wide WebP copy of each published gallery screenshot wider than that, made
//! once per screenshot and project, and deleted when the screenshot leaves the gallery (`domain::gallery`). The
//! thumbnail is a blob like any other; the row is what keeps it (retention and project deletion leave a blob a row
//! names alone).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
CREATE TABLE gallery_thumbnails (
    project_id bigint NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    source_sha256 text NOT NULL,
    thumb_sha256 text NOT NULL REFERENCES blobs(sha256) ON DELETE CASCADE,
    width integer NOT NULL,
    height integer NOT NULL,
    bytes bigint NOT NULL,
    created_at timestamp with time zone NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, source_sha256)
);
CREATE INDEX gallery_thumbnails_thumb_sha256 ON gallery_thumbnails (thumb_sha256);
";
