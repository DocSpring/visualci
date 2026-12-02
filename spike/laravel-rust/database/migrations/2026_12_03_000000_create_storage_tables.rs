//! A slice of the storage design (docs/design-storage.md), as raw SQL: the schema builder has no views, partial
//! indexes or lz4 compression, and the design is written as SQL.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
CREATE TABLE organizations (
    id bigserial PRIMARY KEY,
    pid uuid NOT NULL UNIQUE,
    slug text NOT NULL UNIQUE,
    name text NOT NULL,
    credits_balance bigint NOT NULL DEFAULT 0,
    plan text NOT NULL DEFAULT 'free' CHECK (plan IN ('free', 'team', 'staff')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE memberships (
    id bigserial PRIMARY KEY,
    organization_id bigint NOT NULL REFERENCES organizations ON DELETE CASCADE,
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    role text NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'member', 'viewer')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, user_id)
);

CREATE TABLE projects (
    id bigserial PRIMARY KEY,
    pid uuid NOT NULL UNIQUE,
    organization_id bigint NOT NULL REFERENCES organizations ON DELETE CASCADE,
    slug text NOT NULL,
    name text NOT NULL,
    default_branch text NOT NULL DEFAULT 'main',
    ignore_rules jsonb NOT NULL DEFAULT '[]',
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (organization_id, slug)
);

CREATE TABLE builds (
    id bigserial PRIMARY KEY,
    pid uuid NOT NULL UNIQUE,
    project_id bigint NOT NULL REFERENCES projects ON DELETE CASCADE,
    number integer NOT NULL,
    name text NOT NULL DEFAULT 'default',
    commit_sha text NOT NULL,
    branch text NOT NULL,
    pr_number integer,
    parent_commits jsonb NOT NULL DEFAULT '[]',
    mode text NOT NULL DEFAULT 'ci' CHECK (mode IN ('ci', 'local')),
    state text NOT NULL DEFAULT 'receiving' CHECK (state IN ('receiving', 'processing', 'completed', 'failed')),
    review_state text NOT NULL DEFAULT 'none',
    conclusion text,
    base_build_id bigint REFERENCES builds ON DELETE SET NULL,
    stats jsonb NOT NULL DEFAULT '{}',
    group_depth integer,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    completed_at timestamptz,
    UNIQUE (project_id, number)
);
CREATE INDEX builds_project_branch ON builds (project_id, branch, id DESC);
CREATE INDEX builds_project_commit ON builds (project_id, commit_sha);
CREATE INDEX builds_pending_review ON builds (project_id, id DESC) WHERE review_state = 'pending';
CREATE INDEX builds_active ON builds (state) WHERE state IN ('receiving', 'processing');
CREATE INDEX builds_created_brin ON builds USING brin (created_at);

CREATE TABLE texts (
    sha256 text PRIMARY KEY,
    body text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE texts ALTER COLUMN body SET COMPRESSION lz4;

CREATE TABLE snapshots (
    id bigserial PRIMARY KEY,
    pid uuid NOT NULL UNIQUE,
    build_id bigint NOT NULL REFERENCES builds ON DELETE CASCADE,
    group_key text NOT NULL DEFAULT '',
    name text NOT NULL,
    platform text NOT NULL DEFAULT '',
    kind text NOT NULL CHECK (kind IN ('document', 'image', 'text')),
    source_fingerprint text NOT NULL,
    source_blob text,
    state text NOT NULL DEFAULT 'pending',
    base_snapshot_id bigint REFERENCES snapshots ON DELETE SET NULL,
    review text,
    carried_forward boolean NOT NULL DEFAULT false,
    sourced boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (build_id, name, platform)
);
CREATE INDEX snapshots_build_group_idx ON snapshots (build_id, group_key);
CREATE INDEX snapshots_base_snapshot_idx ON snapshots (base_snapshot_id) WHERE base_snapshot_id IS NOT NULL;

CREATE TABLE snapshot_pages (
    id bigserial PRIMARY KEY,
    snapshot_id bigint NOT NULL REFERENCES snapshots ON DELETE CASCADE,
    position integer NOT NULL,
    op text NOT NULL,
    state text NOT NULL,
    head_image text,
    base_image text,
    head_text_sha text REFERENCES texts,
    base_text_sha text REFERENCES texts,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (snapshot_id, position)
);

CREATE TABLE build_groups (
    build_id bigint NOT NULL REFERENCES builds ON DELETE CASCADE,
    key text NOT NULL,
    hash text NOT NULL,
    snapshot_count integer NOT NULL,
    matched boolean,
    source_build_id bigint REFERENCES builds,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (build_id, key)
);
CREATE INDEX build_groups_source_idx ON build_groups (source_build_id) WHERE source_build_id IS NOT NULL;

CREATE VIEW effective_snapshots AS
  SELECT s.id, s.pid, s.build_id, s.group_key, s.name, s.platform, s.kind, s.source_fingerprint, s.source_blob,
         s.state, s.base_snapshot_id, s.review, s.carried_forward, s.sourced, s.created_at, s.updated_at
  FROM snapshots s
  UNION ALL
  SELECT s.id, s.pid, g.build_id, s.group_key, s.name, s.platform, s.kind, s.source_fingerprint, s.source_blob,
         'unchanged', s.id, NULL, true, true, s.created_at, s.updated_at
  FROM build_groups g
  JOIN snapshots s ON s.build_id = g.source_build_id AND s.group_key = g.key
  WHERE g.source_build_id IS NOT NULL AND s.platform <> 'visualci';
";
