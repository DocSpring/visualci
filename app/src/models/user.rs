use laravel::auth::Authenticatable;
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A person. Everyone signs in through a forge (GitHub or GitLab, their `identities`): there are no passwords and no
/// "remember me" tokens, so the session is the only way a browser stays signed in. MCP clients act for them once they
/// approve a connection.
#[model]
pub struct User {
    pub id: i64,
    pub pid: Uuid,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    pub avatar_url: Option<String>,
    pub staff: bool,
    pub signup_via: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// People are known outside the database by their pid (a UUID), never by their row ID: the session holds it, and so
/// does every OAuth token an MCP client gets (its subject), as today's server does.
impl Authenticatable for User {
    type Id = Uuid;

    fn auth_id(&self) -> Uuid {
        self.pid
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}

/// The session guard's users: found by pid. There's no password login, so nothing is ever found by a login name, and
/// passwords and "remember me" tokens are never stored.
#[laravel::container::singleton]
pub struct Users;

impl laravel::auth::UserProvider for Users {
    type User = User;

    async fn find(&self, pid: &Uuid) -> laravel::Result<Option<User>> {
        User::first_where(User::pid.eq(*pid)).await
    }

    async fn find_for_login(&self, _login: &str) -> laravel::Result<Option<User>> {
        Ok(None)
    }

    async fn update_password(&self, _user: &User, _password: &PasswordHash) -> laravel::Result<()> {
        Err(laravel::Error::msg("VisualCI has no passwords: people sign in with GitHub or GitLab"))
    }

    async fn update_remember_token(&self, _user: &User, _token: &str) -> laravel::Result<()> {
        Ok(())
    }
}
