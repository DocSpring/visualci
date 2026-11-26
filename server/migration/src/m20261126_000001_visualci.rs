use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// VisualCI's schema. Written as SQL because it needs composite unique keys, arrays and check constraints that the
/// column DSL doesn't cover. Entities are generated from it (`cargo loco db entities`).
const UP: &str = r#"
ALTER TABLE users ADD COLUMN github_id BIGINT UNIQUE;
ALTER TABLE users ADD COLUMN github_login TEXT;
ALTER TABLE users ADD COLUMN avatar_url TEXT;

CREATE TABLE organizations (
  id BIGSERIAL PRIMARY KEY,
  pid UUID NOT NULL UNIQUE,
  slug TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  credits_balance BIGINT NOT NULL DEFAULT 0,
  stripe_customer_id TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE memberships (
  id BIGSERIAL PRIMARY KEY,
  organization_id BIGINT NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  role TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'admin', 'member')),
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (organization_id, user_id)
);

CREATE TABLE projects (
  id BIGSERIAL PRIMARY KEY,
  pid UUID NOT NULL UNIQUE,
  organization_id BIGINT NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  slug TEXT NOT NULL,
  name TEXT NOT NULL,
  github_repo TEXT,
  github_installation_id BIGINT,
  default_branch TEXT NOT NULL DEFAULT 'main',
  ci_mode TEXT NOT NULL DEFAULT 'review' CHECK (ci_mode IN ('review', 'strict', 'wait')),
  renderer TEXT NOT NULL DEFAULT 'pdfbox',
  dpi INTEGER NOT NULL DEFAULT 140,
  threshold DOUBLE PRECISION NOT NULL DEFAULT 0,
  ignore_anti_aliasing BOOLEAN NOT NULL DEFAULT false,
  ai_summaries BOOLEAN NOT NULL DEFAULT true,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (organization_id, slug)
);

CREATE TABLE project_tokens (
  id BIGSERIAL PRIMARY KEY,
  project_id BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  token_hash TEXT NOT NULL UNIQUE,
  token_prefix TEXT NOT NULL,
  last_used_at TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE blobs (
  sha256 TEXT PRIMARY KEY,
  size BIGINT NOT NULL,
  content_type TEXT NOT NULL,
  uploaded_at TIMESTAMPTZ,
  pixel_fingerprint TEXT,
  width INTEGER,
  height INTEGER,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE builds (
  id BIGSERIAL PRIMARY KEY,
  pid UUID NOT NULL UNIQUE,
  project_id BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  number INTEGER NOT NULL,
  name TEXT NOT NULL DEFAULT 'default',
  nonce TEXT,
  commit_sha TEXT NOT NULL,
  branch TEXT NOT NULL,
  pr_number INTEGER,
  parent_commits TEXT[] NOT NULL DEFAULT '{}',
  mode TEXT NOT NULL DEFAULT 'ci' CHECK (mode IN ('ci', 'local')),
  subset BOOLEAN NOT NULL DEFAULT false,
  state TEXT NOT NULL DEFAULT 'receiving' CHECK (state IN ('receiving', 'processing', 'completed', 'failed')),
  shard_total INTEGER NOT NULL DEFAULT 1,
  shards_finalized INTEGER[] NOT NULL DEFAULT '{}',
  base_build_id BIGINT REFERENCES builds(id) ON DELETE SET NULL,
  review_state TEXT NOT NULL DEFAULT 'none'
    CHECK (review_state IN ('none', 'pending', 'approved', 'rejected', 'auto_approved')),
  conclusion TEXT CHECK (conclusion IN ('unchanged', 'changes', 'failed')),
  stats JSONB NOT NULL DEFAULT '{}',
  summary TEXT,
  error TEXT,
  github_check_run_id BIGINT,
  finalized_at TIMESTAMPTZ,
  completed_at TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (project_id, number),
  UNIQUE (project_id, nonce)
);
CREATE INDEX builds_project_commit ON builds (project_id, commit_sha);
CREATE INDEX builds_project_branch ON builds (project_id, branch, id DESC);

CREATE TABLE renders (
  id BIGSERIAL PRIMARY KEY,
  source_fingerprint TEXT NOT NULL,
  renderer TEXT NOT NULL,
  source_blob TEXT NOT NULL REFERENCES blobs(sha256),
  state TEXT NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'rendering', 'done', 'failed')),
  attempts INTEGER NOT NULL DEFAULT 0,
  claimed_at TIMESTAMPTZ,
  pages JSONB NOT NULL DEFAULT '[]',
  error TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (source_fingerprint, renderer)
);
CREATE INDEX renders_queue ON renders (state, id) WHERE state IN ('queued', 'rendering');

CREATE TABLE snapshots (
  id BIGSERIAL PRIMARY KEY,
  pid UUID NOT NULL UNIQUE,
  build_id BIGINT NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  platform TEXT NOT NULL DEFAULT '',
  kind TEXT NOT NULL CHECK (kind IN ('document', 'image', 'text')),
  source_fingerprint TEXT NOT NULL,
  source_blob TEXT REFERENCES blobs(sha256),
  render_id BIGINT REFERENCES renders(id),
  engine TEXT CHECK (engine IN ('pdfbox', 'mutool')),
  threshold DOUBLE PRECISION,
  ignore_anti_aliasing BOOLEAN,
  meta JSONB NOT NULL DEFAULT '{}',
  state TEXT NOT NULL DEFAULT 'pending'
    CHECK (state IN ('pending', 'unchanged', 'changed', 'added', 'removed', 'ignored', 'failed')),
  base_snapshot_id BIGINT REFERENCES snapshots(id) ON DELETE SET NULL,
  review TEXT CHECK (review IN ('approved', 'rejected')),
  summary TEXT,
  error TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (build_id, name, platform)
);

CREATE TABLE diffs (
  id BIGSERIAL PRIMARY KEY,
  base_image TEXT NOT NULL,
  head_image TEXT NOT NULL,
  options_key TEXT NOT NULL,
  changed_pixels BIGINT NOT NULL,
  changed_fraction DOUBLE PRECISION NOT NULL,
  size_changed BOOLEAN NOT NULL,
  fingerprint TEXT,
  result JSONB NOT NULL,
  overlay_blob TEXT REFERENCES blobs(sha256),
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (base_image, head_image, options_key)
);

CREATE TABLE snapshot_pages (
  id BIGSERIAL PRIMARY KEY,
  snapshot_id BIGINT NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  op TEXT NOT NULL CHECK (op IN ('unchanged', 'changed', 'inserted', 'removed')),
  state TEXT NOT NULL CHECK (state IN ('unchanged', 'changed', 'ignored', 'variant', 'within_threshold')),
  head_index INTEGER,
  base_index INTEGER,
  head_image TEXT,
  base_image TEXT,
  head_text TEXT,
  base_text TEXT,
  diff_id BIGINT REFERENCES diffs(id),
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (snapshot_id, position)
);

CREATE TABLE variants (
  id BIGSERIAL PRIMARY KEY,
  project_id BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  platform TEXT NOT NULL DEFAULT '',
  page_index INTEGER NOT NULL DEFAULT 0,
  image TEXT NOT NULL,
  created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (project_id, name, platform, page_index, image)
);

CREATE TABLE ignored_changes (
  id BIGSERIAL PRIMARY KEY,
  project_id BIGINT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  platform TEXT NOT NULL DEFAULT '',
  fingerprint TEXT NOT NULL,
  created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (project_id, name, platform, fingerprint)
);

CREATE TABLE reviews (
  id BIGSERIAL PRIMARY KEY,
  build_id BIGINT NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
  user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
  action TEXT NOT NULL CHECK (action IN ('approve', 'reject', 'variant', 'ignore')),
  snapshot_ids BIGINT[] NOT NULL DEFAULT '{}',
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE credit_transactions (
  id BIGSERIAL PRIMARY KEY,
  organization_id BIGINT NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  amount BIGINT NOT NULL,
  balance_after BIGINT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('purchase', 'grant', 'render', 'diff', 'summary', 'refund', 'adjustment')),
  reference TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX credit_transactions_org ON credit_transactions (organization_id, id DESC);
"#;

const DOWN: &str = r#"
DROP TABLE credit_transactions, reviews, ignored_changes, variants, snapshot_pages, diffs, snapshots, renders, builds,
  blobs, project_tokens, projects, memberships, organizations;
ALTER TABLE users DROP COLUMN github_id, DROP COLUMN github_login, DROP COLUMN avatar_url;
"#;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared(UP).await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared(DOWN).await?;
        Ok(())
    }
}
