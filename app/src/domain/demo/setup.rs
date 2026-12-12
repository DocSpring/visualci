//! The screenshots' setup data beside the builds: the repository picker's installations and listings, and the web
//! app's webhook with its last delivery, and the tokens.

use laravel::db;

/// The repository picker's data: the GitHub App installed on Acme (set up for acme; 60 of its 1,260 repositories listed
/// for Ada, web already a project, some she can only write to, two archived) and on her own account (set up for
/// side-project, with a pick of five repositories half made, for the progress page).
pub(super) async fn seed_repository_picker(ada: i64, acme: i64, side: i64) -> laravel::Result<()> {
    for (installation, account_id, login, kind, org) in
        [("1", "5005", "acme", "Organization", acme), ("2", "1001", "ada", "User", side)]
    {
        let result = serde_json::json!({ "installation_id": installation, "account_login": login, "organization": "",
            "organization_created": false, "note": null })
        .to_string();
        db::query!(
            "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, \
               organization_id, set_up_by, installed_by, setup_result) \
             VALUES ({installation}, {account_id}, {login}, {kind}, {org}, {ada}, '1001', {result}::jsonb)"
        )
        .insert()
        .await?;
        db::query!("INSERT INTO user_installations (user_id, installation_id) VALUES ({ada}, {installation})")
            .insert()
            .await?;
    }
    // Acme's listing stopped short: 60 of its 1,260 repositories, so the picker says search finds the rest, and its
    // search (Ada's seed has no GitHub token) offers signing in again.
    db::query!(
        "UPDATE user_installations SET repositories_listed = 60, repositories_total = 1260, \
           repositories_complete = false WHERE user_id = {ada} AND installation_id = '1'"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE github_installations SET setup_result = jsonb_set(setup_result, '{{organization}}', \
           to_jsonb(CASE installation_id WHEN '1' THEN 'acme' ELSE 'side-project' END))"
    )
    .update()
    .await?;
    const NAMES: &[&str] = &[
        "web",
        "api",
        "billing",
        "checkout",
        "design-system",
        "docs",
        "emails",
        "invoices-pdf",
        "mobile",
        "marketing-site",
        "pdf-templates",
        "reports",
        "search",
        "admin",
        "analytics",
        "auth",
        "cli",
        "data-pipeline",
        "edge",
        "forms",
    ];
    let mut n = 0;
    for round in ["", "-v2", "-legacy"] {
        for name in NAMES {
            n += 1;
            let (full, id) = (format!("acme/{name}{round}"), (100 + n).to_string());
            let permission = match n % 9 {
                0 => "write",
                4 => "read",
                _ => "admin",
            };
            let archived = round == "-legacy" && n % 7 == 0;
            let private = n % 3 != 0;
            db::query!(
                "INSERT INTO user_repositories (user_id, installation_id, repository_id, full_name, permission, private, \
                   archived) VALUES ({ada}, '1', {id}, {full}, {permission}, {private}, {archived})"
            )
            .insert()
            .await?;
        }
    }
    db::query!("UPDATE projects SET repository_id = '101' WHERE organization_id = {acme} AND slug = 'web'")
        .update()
        .await?;
    for (i, name) in ["blog", "notes", "dotfiles", "recipes", "talks"].iter().enumerate() {
        let (full, id) = (format!("ada/{name}"), (900 + i).to_string());
        db::query!(
            "INSERT INTO user_repositories (user_id, installation_id, repository_id, full_name, permission, private) \
             VALUES ({ada}, '2', {id}, {full}, 'admin', false)"
        )
        .insert()
        .await?;
    }
    let requested = serde_json::json!([
        { "installation_id": "2", "repository_id": "901", "full_name": "ada/notes" },
        { "installation_id": "2", "repository_id": "902", "full_name": "ada/dotfiles" },
        { "installation_id": "2", "repository_id": "903", "full_name": "ada/recipes" },
        { "installation_id": "2", "repository_id": "904", "full_name": "ada/talks" },
        { "installation_id": "2", "repository_id": "900", "full_name": "ada/blog" },
    ])
    .to_string();
    let linked = serde_json::json!([
        { "project": "notes", "repository": "ada/notes" },
        { "project": "dotfiles", "repository": "ada/dotfiles" },
    ])
    .to_string();
    let skipped = serde_json::json!([
        { "repository": "ada/recipes", "reason": "it's archived on GitHub" },
    ])
    .to_string();
    db::query!(
        "INSERT INTO repository_imports (organization_id, user_id, requested, linked, skipped) \
         VALUES ({side}, {ada}, {requested}::jsonb, {linked}::jsonb, {skipped}::jsonb)"
    )
    .insert()
    .await?;
    Ok(())
}

/// The web app's webhook, set after its builds (so they queue nothing), with its last delivery: accepted five minutes
/// before the screenshots' clock (`VISUALCI_NOW`, 15:00 on 20 November 2026).
pub(super) async fn seed_webhook(project_id: i64) -> laravel::Result<()> {
    let sealed =
        laravel::crypt::encrypt_string("seeded-webhook-secret").map_err(|e| laravel::Error::msg(e.to_string()))?;
    db::query!(
        "UPDATE projects SET webhook_url = 'https://hooks.acme.test/visualci', webhook_secret_enc = {sealed} \
         WHERE id = {project_id}"
    )
    .update()
    .await?;
    db::query!(
        "INSERT INTO webhook_deliveries (project_id, event, dedupe_key, payload, state, attempts, response_status, \
           sent_at, created_at, updated_at) \
         VALUES ({project_id}, 'build.completed', 'seed', '{{}}', 'sent', 1, 200, timestamptz '2026-11-20 14:55:00+00', \
           timestamptz '2026-11-20 14:55:00+00', timestamptz '2026-11-20 14:55:00+00')"
    )
    .insert()
    .await?;
    Ok(())
}

/// Review reminders' two states in a project's settings (sc-12356): Invoices posts them to a Slack channel (its URL
/// ends in `abcd`, and its last post went five minutes before the screenshots' clock), and the marketing site has
/// them turned off, so its Slack form is dimmed. Neither project's settings were in another screenshot.
pub(super) async fn seed_review_reminders(slack_project_id: i64, off_project_id: i64) -> laravel::Result<()> {
    let sealed = laravel::crypt::encrypt_string("https://hooks.slack.com/services/T0SEED/B0SEED/seededabcd")
        .map_err(|e| laravel::Error::msg(e.to_string()))?;
    let id = slack_project_id;
    db::query!("UPDATE projects SET slack_webhook_enc = {sealed} WHERE id = {id}").update().await?;
    db::query!(
        "INSERT INTO webhook_deliveries (project_id, event, dedupe_key, payload, state, attempts, response_status, \
           sent_at, created_at, updated_at) \
         VALUES ({id}, 'slack.review_waiting', 'seed-slack', '{{}}', 'sent', 1, 200, \
           timestamptz '2026-11-20 14:55:00+00', timestamptz '2026-11-20 14:55:00+00', \
           timestamptz '2026-11-20 14:55:00+00')"
    )
    .insert()
    .await?;
    let off = off_project_id;
    db::query!("UPDATE projects SET review_reminders = false WHERE id = {off}").update().await?;
    Ok(())
}

/// A token (its plaintext is never needed: the screenshots show only its prefix, fixed afterwards).
pub(super) async fn seed_token(table: &str, owner: i64, name: &str, prefix: &str) -> laravel::Result<()> {
    let token = format!("{prefix}_{}", laravel::str::uuid7().simple());
    let hash = crate::models::token_hash(&token);
    if table == "user_tokens" {
        db::query!(
            "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
             VALUES ({owner}, {name}, {hash}, {prefix}, now(), now())"
        )
        .insert()
        .await?;
    } else {
        db::query!(
            "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
             VALUES ({owner}, {name}, {hash}, {prefix}, now(), now())"
        )
        .insert()
        .await?;
    }
    Ok(())
}
