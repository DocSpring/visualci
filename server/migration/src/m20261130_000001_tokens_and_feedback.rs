//! Personal access tokens: a user's own tokens, for the MCP server and scripts, with everything that user can do in
//! the web app. Only their SHA-256 is kept, like project tokens.
//!
//! Feedback (Standard Support level 1, standardsupport.dev): one-way reports from agents about VisualCI itself.
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261130_000001_tokens_and_feedback"
    }
}

const UP: &str = r#"
CREATE TABLE user_tokens (
  id BIGSERIAL PRIMARY KEY,
  user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  token_hash TEXT NOT NULL UNIQUE,
  token_prefix TEXT NOT NULL,
  last_used_at TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX user_tokens_user_id ON user_tokens (user_id);

CREATE TABLE feedback (
  id BIGSERIAL PRIMARY KEY,
  pid UUID NOT NULL UNIQUE,
  -- Who sent it: a person (personal access token) or a project (project token).
  user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
  project_id BIGINT REFERENCES projects(id) ON DELETE SET NULL,
  -- The account it counts against, for rate limits and idempotency keys: `user:<id>` or `project:<id>`.
  account TEXT NOT NULL,
  title TEXT NOT NULL,
  kind TEXT NOT NULL,
  description TEXT NOT NULL,
  impact TEXT,
  task TEXT,
  request_ids JSONB NOT NULL DEFAULT '[]',
  tool TEXT,
  error TEXT,
  suggestion TEXT,
  category TEXT,
  source TEXT NOT NULL DEFAULT 'agent',
  session TEXT,
  agent JSONB,
  idempotency_key TEXT,
  -- Filled in by the server: how it arrived (mcp or api) and the client's user agent.
  channel TEXT NOT NULL,
  client TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (account, idempotency_key)
);
CREATE INDEX feedback_account_created ON feedback (account, created_at);
"#;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared(UP).await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection().execute_unprepared("DROP TABLE feedback; DROP TABLE user_tokens;").await?;
        Ok(())
    }
}
