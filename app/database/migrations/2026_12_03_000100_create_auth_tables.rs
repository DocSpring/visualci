use laravel::db::AnyTransaction;

/// Forge accounts, personal and project tokens, and the waitlist (sc-8900, the auth side). `project_tokens.project_id`
/// gets its foreign key once the domain tables exist.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("identities", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            // "github" or "gitlab"; `site` is a self-managed GitLab's host, empty for gitlab.com and GitHub
            table.string("forge");
            table.string("site").default("");
            table.string("forge_user_id");
            table.string("login");
            table.timestamps();
            table.unique(["forge", "site", "forge_user_id"]);
        })
        .await?;

    // Personal access tokens (`vcu_…`): whatever their user can do, in every organization they belong to
    tx.schema()
        .create("user_tokens", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.string("name");
            // SHA-256 of the token, hex; the token itself is shown once
            table.string("token_hash").unique();
            table.string("token_prefix");
            table.timestamp("last_used_at").nullable();
            table.timestamps();
        })
        .await?;

    // Project tokens (`vci_…`): CI's, for one project
    tx.schema()
        .create("project_tokens", |table| {
            table.id();
            table.big_integer("project_id").index();
            table.string("name");
            table.string("token_hash").unique();
            table.string("token_prefix");
            table.timestamp("last_used_at").nullable();
            table.timestamps();
        })
        .await?;

    // Closed sign-ups: someone new who signs in is written here instead of getting an account
    tx.schema()
        .create("waitlist", |table| {
            table.id();
            table.string("forge");
            table.string("site").default("");
            table.string("forge_user_id");
            table.string("login");
            table.text("name").nullable();
            table.text("email").nullable();
            // "web", or "mcp: <client name>"
            table.text("source");
            table.timestamps();
            table.unique(["forge", "site", "forge_user_id"]);
        })
        .await
}
