use laravel::db::AnyTransaction;

/// People, and their sessions. Everyone signs in through a forge (GitHub or GitLab): `password` stays empty, and the
/// forge accounts are in `identities`.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.uuid("pid").unique();
            table.string("name");
            table.string("email").unique();
            table.timestamp("email_verified_at").nullable();
            table.string("password").default("");
            table.remember_token();
            table.text("avatar_url").nullable();
            // VisualCI's own team: the admin MCP endpoint and staff pages
            table.boolean("staff").default(false);
            // How they signed up ("github", "github, from an MCP client's sign-in"), for the team's sign-up notice
            table.text("signup_via").nullable();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("sessions", |table| {
            table.string("id").primary();
            table.big_integer("user_id").nullable().index();
            table.string("ip_address").length(45).nullable();
            table.text("user_agent").nullable();
            table.long_text("payload");
            table.timestamp("last_activity").index();
        })
        .await
}
