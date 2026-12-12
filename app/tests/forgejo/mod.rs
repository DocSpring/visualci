//! Codeberg and Forgejo as a forge (sc-8518): linking, the hourly recheck and sync, statuses and comments (`link`),
//! signing in (`sign_in`), and the webhook (`webhook`), with the people and repositories they share.

mod link;
mod sign_in;
mod webhook;

pub use app::forge::{ForgeKind, Repository};
pub use app::models::{Project, User};
pub use app::testing::fixtures;
pub use laravel::db;
pub use laravel::http::client;
pub use laravel::model::create;
pub use laravel::testing::prelude::*;

/// Codeberg configured with its sign-in offered: the bot, the sign-in application and the hooks one.
pub fn forgejo() -> Application {
    configured().with_env("VISUALCI_FORGEJO_SIGN_IN", "true").create()
}

/// Codeberg configured as production configures it since 12 Dec 2026: everything set up, sign-in not offered.
pub fn forgejo_unoffered() -> Application {
    configured().create()
}

fn configured() -> laravel::foundation::ApplicationBuilder {
    app::testing::configure()
        .with_env("VISUALCI_FORGEJO_BOT_TOKEN", "bot-token")
        .with_env("FORGEJO_CLIENT_ID", "sign-in-id")
        .with_env("FORGEJO_CLIENT_SECRET", "sign-in-secret")
        .with_env("FORGEJO_HOOKS_CLIENT_ID", "hooks-id")
        .with_env("FORGEJO_HOOKS_CLIENT_SECRET", "hooks-secret")
}

pub async fn person(name: &str, email: &str) -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
}

/// `user_id`'s Codeberg identity: Codeberg user `id`, `login`.
pub async fn codeberg_identity(user_id: i64, id: &str, login: &str) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({user_id}, 'forgejo', '', {id}, {login}, now(), now())"
    )
    .insert()
    .await
    .map(|_| ())
}

/// `acme`, with `admin` its admin, and its project `web`, not linked yet.
pub async fn acme_web(admin: &User) -> laravel::Result<Project> {
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, admin, "admin").await?;
    fixtures::project(&org, "web").await
}

/// Links project `id` to codeberg.org/acme/web (repository 9) through VisualCI's bot.
pub async fn link_to_codeberg(id: i64) -> laravel::Result<Project> {
    db::query!(
        "UPDATE projects SET forge = 'forgejo', forge_installation = 'bot', repository_id = '9', \
           repository_url = 'https://codeberg.org/acme/web' WHERE id = {id}"
    )
    .update()
    .await?;
    Project::find_or_fail(id).await
}
