use laravel::db::AnyTransaction;

/// Self-managed GitLab instances (ported as today's): an organization registers its instance's base URL and the OAuth
/// application its admin made there, the secret encrypted with `secrets::encrypt`. People sign in there (an identity's
/// `site` is the instance's base URL), and a project on it links with an access token, also encrypted.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "CREATE TABLE gitlab_instances (
           id BIGSERIAL PRIMARY KEY,
           pid UUID NOT NULL UNIQUE,
           organization_id BIGINT NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
           base_url TEXT NOT NULL,
           client_id TEXT NOT NULL,
           client_secret_enc TEXT NOT NULL,
           created_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
           created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
           updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
           UNIQUE (organization_id, base_url)
         );
         CREATE INDEX gitlab_instances_base_url ON gitlab_instances (base_url);",
    )
    .unprepared()
    .await?;
    Ok(())
}
