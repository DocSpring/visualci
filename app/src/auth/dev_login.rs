//! The development sign-in (`POST /auth/dev-login`): development and tests only, so anyone can sign in as anyone
//! there without a forge.

use laravel::auth::Auth;
use laravel::config::app::Environment;
use laravel::db;
use laravel::model::create;
use laravel::prelude::*;

use super::sign_in::{SignedUp, signed_in_hint};
use crate::config::DevLogin;
use crate::models::User;

/// Whether `env` is a development one (`local` or `testing`), where the development sign-in may run.
pub(crate) fn development(env: &Environment) -> bool {
    matches!(env, Environment::Local | Environment::Testing)
}

impl DevLogin {
    /// Whether the development sign-in is on here: the flag, in development.
    #[must_use]
    pub fn allowed(&self) -> bool {
        self.enabled && development(&laravel::config().app.env)
    }

    /// Whether to register `POST /auth/dev-login` at all: only in development, with the flag on. Anywhere else the
    /// route doesn't exist.
    #[must_use]
    pub fn routable(config: &laravel::config::Config) -> bool {
        config.section::<Self>().enabled && development(&config.app.env)
    }

    /// Anything but development refuses to boot with `VISUALCI_DEV_LOGIN` on: it would let anyone sign in as anyone.
    ///
    /// # Errors
    /// That.
    pub fn check(&self, env: &Environment) -> laravel::Result<()> {
        if self.enabled && !development(env) {
            return Err(laravel::Error::msg(format!(
                "VISUALCI_DEV_LOGIN is on with APP_ENV={}: it lets anyone sign in as anyone, so it runs only in local or \
                 testing. Remove it from the environment.",
                env.as_str()
            )));
        }
        Ok(())
    }
}

#[laravel::input]
#[validate(anyone)]
pub struct DevLoginInput {
    #[validate(required, email)]
    email: String,
}

/// `POST /auth/dev-login` (development and tests only, registered only when [`DevLogin::routable`]): signs in as the
/// user with this email, made if there's none (verified, and asked how they heard about VisualCI like any new
/// account). It checks [`DevLogin::allowed`] again itself.
pub async fn dev_login(
    dev: laravel::config::Section<DevLogin>,
    auth: Auth<User>,
    hosts: laravel::config::Section<crate::config::HostUrls>,
    Valid(p): Valid<DevLoginInput>,
) -> laravel::Result<laravel::http::Response> {
    if !dev.allowed() {
        return Err(laravel::abort(404));
    }
    let email = p.email.trim().to_lowercase();
    let user = match User::query().filter(User::email.eq(&email)).first().await? {
        Some(user) => user,
        None => {
            let name = email.split('@').next().unwrap_or("dev").to_string();
            let user = create!(User {
                pid: laravel::str::uuid7(),
                name: name,
                email: email.clone(),
                email_verified_at: Some(laravel::now()),
                staff: false,
            })
            .await?;
            let user_id = user.id;
            db::query!("UPDATE users SET heard_about_pending = true WHERE id = {user_id}").update().await?;
            SignedUp { user_id, via: "dev".to_string() }.dispatch().await?;
            user
        }
    };
    auth.login(&user).await?;
    Ok(laravel::http::Response::new(Json(serde_json::json!({ "ok": true }))).with_cookie(signed_in_hint(&hosts, true)))
}
