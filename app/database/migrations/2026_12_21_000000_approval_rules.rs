//! Who may approve in a project (sc-10232). By default everyone with Write or Admin approves, and an
//! organization admin can name people who can't (`approval_rules` with `list = 'blocked'`): on that project they read
//! and comment, like a read-only member. A project can instead allow only its approvers (`approvers_mode = 'only'`,
//! entries with `list = 'approvers'`): people, or GitHub teams (`@org/team`). Each mode keeps its
//! own list, so switching between them never turns one list into the other. The lists apply to admins too (GitHub's
//! Maintain makes an admin). Every change to them is recorded in `approval_audit`.
//!
//! Project tokens become upload-only by default (`tokens_can_approve` off). Projects whose token approved a build in the
//! last 30 days keep it on, so their pipelines don't stop approving overnight; a project whose admin had turned it off
//! keeps it off. (Accepting a variant or ignoring a change writes no review row, so only approvals count.)

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE projects ADD COLUMN approvers_mode text NOT NULL DEFAULT 'except'
  CONSTRAINT projects_approvers_mode_check CHECK (approvers_mode IN ('except', 'only'));
CREATE TABLE approval_rules (
  id bigserial PRIMARY KEY,
  project_id bigint NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
  list text NOT NULL CONSTRAINT approval_rules_list_check CHECK (list IN ('blocked', 'approvers')),
  user_id bigint REFERENCES users (id) ON DELETE CASCADE,
  team text,
  created_by bigint REFERENCES users (id) ON DELETE SET NULL,
  created_at timestamp with time zone NOT NULL DEFAULT now(),
  CONSTRAINT approval_rules_one_of CHECK ((user_id IS NULL) <> (team IS NULL)),
  CONSTRAINT approval_rules_team_only_approvers CHECK (team IS NULL OR list = 'approvers')
);
CREATE TABLE approval_audit (
  id bigserial PRIMARY KEY,
  project_id bigint NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
  user_id bigint REFERENCES users (id) ON DELETE SET NULL,
  before jsonb NOT NULL,
  after jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL DEFAULT now()
);
CREATE INDEX approval_audit_project_idx ON approval_audit (project_id, id DESC);
CREATE UNIQUE INDEX approval_rules_user_idx ON approval_rules (project_id, list, user_id) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX approval_rules_team_idx ON approval_rules (project_id, list, team) WHERE team IS NOT NULL;
ALTER TABLE projects ALTER COLUMN tokens_can_approve SET DEFAULT false;
UPDATE projects p SET tokens_can_approve = p.tokens_can_approve AND EXISTS (
  SELECT 1 FROM reviews r JOIN builds b ON b.id = r.build_id
  WHERE b.project_id = p.id AND r.source = 'project_token' AND r.action = 'approve'
    AND r.created_at > now() - interval '30 days');
";
